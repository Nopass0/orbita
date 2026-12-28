"""Tests for the screenshot verifier's reference data and diagnostic path."""
import hashlib
import importlib.util
import struct
import subprocess
import sys
import unittest
import zlib
from pathlib import Path
from tempfile import TemporaryDirectory

spec = importlib.util.spec_from_file_location("verify_screenshot_crop",
    Path(__file__).with_name("verify-screenshot-crop.py"))
verify = importlib.util.module_from_spec(spec)
spec.loader.exec_module(verify)


def chunk(kind, body):
    return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))


def fixture(scanlines):
    return (verify.PNG + chunk(b"IHDR", struct.pack(">IIBBBBB", 2, 2, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(scanlines)) + chunk(b"IEND", b""))


class ComparisonTest(unittest.TestCase):
    def test_nonzero_offset_uses_rgb_row_stride(self):
        pixels = bytes(range(36))
        frame = verify.ppm(b"P6\n4 3\n255\n" + pixels)
        crop = pixels[15:21] + pixels[27:33]
        capture = verify.png(fixture(b"\0" + crop[:6] + b"\0" + crop[6:]))
        self.assertEqual(verify.compare(frame, capture, 1, 1), crop)
        with self.assertRaisesRegex(ValueError, r"first mismatch at \(0,1\)"):
            verify.compare(frame, capture, 0, 1)
        with self.assertRaisesRegex(ValueError, "outside"):
            verify.compare(frame, capture, 3, 1)

    def test_cli_reports_exact_digest_and_first_shifted_pixel(self):
        pixels = bytes(range(36))
        rgb = pixels[15:21] + pixels[27:33]
        with TemporaryDirectory(prefix="orbita crop ") as tmp:
            frame = Path(tmp, "source frame.ppm")
            frame.write_bytes(b"P6\n4 3\n255\n" + pixels)
            capture = Path(tmp, "guest crop.png")
            capture.write_bytes(fixture(b"\0" + rgb[:6] + b"\0" + rgb[6:]))
            command = [sys.executable, "-X", "utf8", str(Path(verify.__file__).resolve()), str(frame), str(capture)]
            accepted = subprocess.run([*command, "--x", "1", "--y", "1"],
                                      capture_output=True, text=True, encoding="utf-8", timeout=10)
            self.assertEqual(accepted.returncode, 0, accepted.stderr)
            self.assertEqual(accepted.stderr, "")
            self.assertIn(hashlib.sha256(rgb).hexdigest(), accepted.stdout)
            rejected = subprocess.run([*command, "--x", "0", "--y", "1"],
                                      capture_output=True, text=True, encoding="utf-8", timeout=10)
            self.assertEqual(rejected.returncode, 1, rejected.stderr)
            self.assertEqual(rejected.stdout, "")
            self.assertIn("first mismatch at (0,1): PNG #0f1011, frame #0c0d0e", rejected.stderr)

    def test_ppm_preserves_whitespace_as_first_pixel(self):
        self.assertEqual(bytes(verify.ppm(b"P6\n1 1\n255\n\n\r ")[2]), b"\n\r ")

    def test_rejects_crc_trailing_and_filter(self):
        data = fixture(bytes(14))
        with self.assertRaisesRegex(ValueError, "checksum"):
            verify.png(data[:-1] + bytes([data[-1] ^ 1]))
        with self.assertRaisesRegex(ValueError, "trailing"):
            verify.png(data + b"x")
        with self.assertRaisesRegex(ValueError, "filter 0"):
            verify.png(fixture(b"\2" + bytes(13)))

    def test_sub_filter_wraps_channels_and_resets_each_row(self):
        first = bytes([1, 240, 200, 40, 33, 55, 250])
        second = bytes([1, 10, 11, 12, 1, 2, 3])
        expected = bytes([240, 200, 40, 17, 255, 34, 10, 11, 12, 11, 13, 15])
        self.assertEqual(verify.png(fixture(first + second)), (2, 2, expected))
        plain = bytes([0]) + expected[6:]
        self.assertEqual(verify.png(fixture(first + plain)), (2, 2, expected))

    def test_rejects_excess_scanlines(self):
        with self.assertRaisesRegex(ValueError, "excess"):
            verify.png(fixture(bytes(200)))


if __name__ == "__main__":
    unittest.main()
