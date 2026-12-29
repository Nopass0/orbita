"""Host checks for signed samples, expected events and frame predicates."""
import hashlib
from pathlib import Path
import runpy
import sys
from unittest import TestCase
from unittest.mock import Mock, patch
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
case = runpy.run_path(str(HERE / "qemu-apk-window.py"))
trace = case["trace"]


def pixels(paper, rows):
    # Test predicate boundaries in memory only. The real guest test also
    # requires actual signed files and a complete protected return trace.
    data = bytearray([paper]) * (3 * 480 * 1040)
    for y, width, height in rows:
        left = 240 - width // 2
        for x in range(left, left + width, 2):
            for row in range(y - 6, y - 6 + height):
                data[(480 * row + x) * 3 + 1] = 255 - paper
    return data


class AndroidWindows(TestCase):
    def test_signed_examples_and_isolated_routes(self):
        for app, digest in case["DIGESTS"].items():
            apk = case["ROOT"] / f"crates/orbita-apk/tests/{app}/{app.capitalize()}.apk"
            self.assertEqual(hashlib.sha256(apk.read_bytes()).hexdigest(), digest)
            with ZipFile(apk) as archive:
                dex = archive.read("classes.dex")
                for api in ((b"getVisibility", b"setVisibility") if app == "frame" else
                            (b"setTheme", b"getDimensionPixelOffset", b"getDimensionPixelSize")):
                    self.assertIn(api, dex)
            for arm in (True, False):
                argv = ["window", "--app", app, "--out", "target/window"]
                if arm:
                    argv.append("--arm")
                check = Mock()
                with patch.dict(trace.release, check=check), patch.object(sys, "argv", argv):
                    case["main"]()
                args = check.call_args
                self.assertEqual((args.args[0].arm, args.args[2]), (arm, apk))
                self.assertEqual(args.kwargs["seed"], "seed-android-" + app)
                self.assertEqual(args.kwargs["saved"], f"/home/user/Android/dev.orbita.{app}.apk")

    def test_overlap_rejects_the_wrong_layer_and_repeated_or_missing_taps(self):
        visible = case["visible"]
        upper = pixels(0, [(167, 73, 14)])
        lower = pixels(0, [(167, 83, 14)])
        first = visible(upper, "frame", "Hide top", {})
        self.assertIsNotNone(first)
        self.assertIsNotNone(visible(lower, "frame", "Show top", first))
        self.assertIsNone(visible(upper, "frame", "Show top", first))
        self.assertIsNone(visible(lower, "frame", "Hide top", first))
        steps = case["STEPS"]["frame"]
        self.assertEqual({row[1] for row in steps[1:]}, {167})
        self.assertEqual([pair for step in steps for pair in step[-1]],
                         [(2, 2), (11, 14), (6, 7), (9, 12), (6, 7), (9, 12)])

    def test_caption_contrast_controls_and_reopened_theme(self):
        visible = case["visible"]
        lines = [(489, 73, 14), (543, 159, 17), (605, 159, 15)]
        black = pixels(0, [(445, 35, 14)] + lines)
        white = pixels(255, [(445, 37, 14)] + lines)
        start = visible(black, "black", "Dark", {})
        self.assertIsNotNone(start)
        self.assertIsNotNone(visible(white, "white", "Light", start))
        self.assertIsNone(visible(white, "black", "Dark", start))
        self.assertIsNone(visible(black, "white", "Light", start))
        self.assertIsNone(visible(pixels(0, [(445, 35, 14)]), "black", "Dark", start))
        self.assertIsNone(visible(pixels(0, [(445, 35, 14)] + lines[::-1][1:]),
                                  "black", "Dark", start))

    def test_exact_boolean_storage_is_bound_to_the_apk(self):
        day, night = (case["record"](state) for state in (True, False))
        self.assertEqual(day[:-1], night[:-1])
        self.assertEqual(day[-1:], b"\x01")
        self.assertEqual(night[-1:], b"\x00")
        self.assertIn(bytes.fromhex(case["DIGESTS"]["shade"]), day)
        self.assertIn(b"\x0aappearance\x03day\x01", day)
        read = Mock(return_value=day)
        check = case["snapshot"]
        self.assertEqual(check("shade", read, "reopened")["bytes"], len(day))
        for app, stage in [("shade", "opened"), ("shade", "restored"), ("frame", "hidden")]:
            with self.assertRaises(RuntimeError):
                check(app, read, stage)
