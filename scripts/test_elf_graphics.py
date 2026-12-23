"""Offline contract tests for optional Servo and desktop profile proofs."""
import base64
import hashlib
import io
from pathlib import Path
import runpy
import struct
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import zlib

scripts = Path(__file__).parent
graphics = runpy.run_path(str(scripts / "elf_graphics.py"))
fixture = runpy.run_path(str(scripts / "elf-fixture.py"))
profile = runpy.run_path(str(scripts / "elf_profile.py"))
runner = runpy.run_path(str(scripts / "qemu-elf.py"))


def png(color="50bd79", extra=b"", method=0):
    def chunk(tag, payload):
        return (len(payload).to_bytes(4, "big") + tag + payload +
                zlib.crc32(tag + payload).to_bytes(4, "big"))
    header = struct.pack(">IIBBBBB", 320, 240, 8, 2, 0, 0, 0)
    data = bytearray((1 + 320 * 3) * 240)
    data[0] = method
    for x, y, rgb in ((6, 6, "101c34"), (30, 110, "1b3154"), (55, 175, color), (265, 175, color)):
        i = y * 961 + 1 + 3 * x
        data[i:i + 3] = bytes.fromhex(rgb)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(data + extra)) + chunk(b"IEND", b""))


def report(blob):
    rows = [f"[app] elf: servo PNG {len(blob)} {hashlib.sha256(blob).hexdigest()}"]
    for i in range(0, len(blob), 96):
        rows.append(f"[app] elf: servo row {i // 96} {blob[i:i+96].hex()}")
    return "\r\n".join(rows)


def archive(files):
    out = io.BytesIO()
    with tarfile.open(mode="w:gz", fileobj=out) as tar:
        for name, data in files:
            member = tarfile.TarInfo(name)
            member.size = len(data)
            tar.addfile(member, io.BytesIO(data))
    return out.getvalue()


class ServoProof(unittest.TestCase):
    def test_local_and_http_suites_exercise_the_same_engine(self):
        for suite in ("servo-page", "servo-http", "servo-live"):
            profiles, commands = fixture["script"](suite)
            self.assertEqual(profiles, ["servo"])
            self.assertEqual(commands[0], ["@profile", "servo"])
            self.assertEqual(commands[1][0], "@servo-live" if suite == "servo-live" else "@servo-page")
            packages = list(fixture["catalog"](profiles))
            self.assertTrue({"deb-libegl-mesa0", "deb-ca-certificates",
                             "deb-fonts-dejavu-core", "servo"} <= {p[0] for p in packages})
            with tempfile.TemporaryDirectory() as tmp, patch.dict(
                    fixture["archive"].__globals__, catalog=lambda _: []):
                file = Path(tmp) / "page.tgz"
                fixture["archive"](suite, file, Path(tmp), False)
                with tarfile.open(file) as tar:
                    names = tar.getnames()
                    for resource in ("servo.html", "servo.css", "servo.js"):
                        self.assertEqual("home/" + resource in names, suite != "servo-http")
                    self.assertFalse(any(n.endswith(".png") for n in names))

    def test_webdriver_screenshot_checks_encoded_data_and_actual_pixels(self):
        data = png()
        body = report(base64.b64encode(data)).replace("servo PNG", "servo base64")
        self.assertEqual(graphics["verify"](body, live=True), data)
        with self.assertRaises(ValueError):
            graphics["verify"](body)
        for invalid in [report(data), report(b"64!").replace("servo PNG", "servo base64"),
                        report(base64.b64encode(png("f59852"))).replace("servo PNG", "servo base64")]:
            with self.assertRaises(ValueError):
                graphics["verify"](invalid, live=True)

    def test_live_suite_needs_an_actual_action_on_the_running_page(self):
        data = png()
        log = "\n".join(["UEFI entry reached", "ring3: fault-kill ok=true",
                         "elf: x86_64 syscall FS SSE OK ticks=1", "autorun3 elf-probe exit=0 ring3",
                         *runner["REQUIRED"]["servo-live"],
                         report(base64.b64encode(data)).replace("servo PNG", "servo base64")])
        self.assertEqual(runner["verify"]("servo-live", log), data)
        for marker in ("click updated title", "GET /status", "POST /session", "Orbita Servo JS"):
            with self.assertRaisesRegex(ValueError, "missing guest evidence"):
                runner["verify"]("servo-live", log.replace(marker, ""))

    def test_frame_requires_complete_crc_checked_guest_data(self):
        data = png()
        text = report(data)
        self.assertEqual(graphics["verify"](text), data)
        for bad in (text[:-1], text + "\n" + text, text.replace("row 0 ", "row 1 "),
                    report(data[:-2] + b"xx"), report(png(method=5)), report(png(extra=b"x"))):
            with self.assertRaises(ValueError):
                graphics["verify"](bad)

    def test_pre_script_color_fails_even_with_an_intact_png(self):
        with self.assertRaisesRegex(ValueError, "CSS/JS pixel"):
            graphics["verify"](report(png("f59852")))

    def test_profile_archive_checks_all_hashes_before_packing(self):
        records = [("one", 3, hashlib.sha256(b"abc").hexdigest(), "url")]
        item = ("archives/one", b"abc")
        valid = archive([("test.args", b"@profile\tone\n"), item])
        profile["verify"](io.BytesIO(valid), records)
        for data in [valid[:-3], archive([]), archive([item, item]), archive([item, ("../tmp", b"")]),
                     archive([("archives/one", b"def")]), archive([("archives/one", b"extra")])]:
            with self.assertRaises((EOFError, ValueError, tarfile.TarError, OSError)):
                profile["verify"](io.BytesIO(data), records)
