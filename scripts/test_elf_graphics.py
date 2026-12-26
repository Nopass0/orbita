"""Offline contract tests for optional Servo and desktop profile proofs."""
import base64
import gzip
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


def png(color="50bd79", extra=b"", method=0, shades=0, video=False):
    def chunk(tag, payload):
        return (len(payload).to_bytes(4, "big") + tag + payload +
                zlib.crc32(tag + payload).to_bytes(4, "big"))
    header = struct.pack(">IIBBBBB", 320, 240, 8, 2, 0, 0, 0)
    data = bytearray((1 + 320 * 3) * 240)
    data[0] = method
    for i in range(shades):
        data[1+3*i:4+3*i] = bytes([i] * 3)
    if video:
        for i in range(80):
            at = 100 * 961 + 1 + (50 + i * 2) * 3
            data[at:at+3] = bytes([i, 42, 84])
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
    def test_media_profile_excludes_the_local_test_page_from_browser_packages(self):
        baseline = {p[0] for p in fixture["catalog"](["servo"])}
        packages = list(fixture["catalog"](["servo-media"]))
        ids = {p[0] for p in packages}
        self.assertEqual(len(ids), len(packages))
        self.assertTrue(baseline < ids)
        self.assertTrue({"deb-libvpx9", "deb-libopus0", "deb-gstreamer1_0-plugins-good"} <= ids - baseline)
        for suite in ("servo-media", "servo-webm"):
            profiles, commands = fixture["script"](suite)
            self.assertEqual(profiles, ["servo-media"])
            self.assertEqual(commands[0], ["@profile", "servo-media"])
            with tempfile.TemporaryDirectory() as tmp, patch.dict(
                    fixture["archive"].__globals__, catalog=lambda _: []):
                dst = Path(tmp) / "media.tgz"
                fixture["archive"](suite, dst, Path(tmp), False)
                with tarfile.open(dst) as tar:
                    items = {"test.args"}
                    if suite == "servo-webm":
                        items.update({"home/media.html", "home/orbit.webm"})
                        self.assertEqual(commands[1], ["@servo-media"])
                        clip = tar.extractfile("home/orbit.webm").read()
                        self.assertIn(b"V_VP8", clip)
                        self.assertIn(b"A_OPUS", clip)
                        self.assertEqual(hashlib.sha256(clip).hexdigest(),
                                         "3f7fc28adc725013f93b4fb1cd75f15f3d1ad6f8d475955cf2f05bc9f2043240")
                    self.assertEqual(set(tar.getnames()), items)

    def test_media_requires_different_positions_and_nonblank_video_pixels(self):
        def verify(data, times):
            marker = f"[app] elf: Servo WebM two frames 160x90 {times}\n"
            log = marker + report(base64.b64encode(data)).replace("servo PNG", "servo base64")
            return graphics["verify"](log, live=True, media=True)
        sample = png(video=True)
        self.assertEqual(verify(sample, "113 579"), sample)
        for times in ("0 800", "333 333", "800 850", "none none"):
            with self.assertRaisesRegex(ValueError, "playback positions"):
                verify(sample, times)
        with self.assertRaisesRegex(ValueError, "blank WebM"):
            verify(png(shades=128), "110 460")

    def test_local_and_http_suites_exercise_the_same_engine(self):
        for suite in ("servo-page", "servo-http", "servo-live", "servo-navigation", "servo-https"):
            profiles, commands = fixture["script"](suite)
            self.assertEqual(profiles, ["servo"])
            self.assertEqual(commands[0], ["@profile", "servo"])
            command = "@servo-page" if suite in ("servo-page", "servo-http") else "@" + suite
            self.assertEqual(commands[1][0], command)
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
                        self.assertEqual("home/" + resource in names, suite in ("servo-page", "servo-live"))
                    self.assertNotIn("home/next.html", names)
                    self.assertNotIn("home/answer.txt", names)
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

    def test_https_checks_new_dom_and_rejects_almost_blank_frames(self):
        def verify(data, url="https://example.com/"):
            log = "\n".join(["UEFI entry reached", "ring3: fault-kill ok=true",
                             "elf: x86_64 syscall FS SSE OK ticks=1", "autorun3 elf-probe exit=0 ring3",
                             *runner["REQUIRED"]["servo-https"],
                             report(base64.b64encode(data)).replace("servo PNG", "servo base64")])
            return runner["verify"]("servo-https", log.replace("https://example.com/", url))
        sample = png("000000", shades=16)
        self.assertEqual(verify(sample), sample)
        with self.assertRaisesRegex(ValueError, "empty public page"):
            verify(png())
        with self.assertRaisesRegex(ValueError, "missing guest evidence"):
            verify(sample, "http://example.com/")

    def test_repeat_navigation_needs_the_intermediate_document(self):
        data = png()
        log = "\n".join(["UEFI entry reached", "ring3: fault-kill ok=true",
                         "elf: x86_64 syscall FS SSE OK ticks=1", "autorun3 elf-probe exit=0 ring3",
                         *runner["REQUIRED"]["servo-navigation"],
                         report(base64.b64encode(data)).replace("servo PNG", "servo base64")])
        self.assertEqual(runner["verify"]("servo-navigation", log), data)
        for marker in ("navigation 1", "navigation 2", "navigation 3", "next.html"):
            with self.assertRaisesRegex(ValueError, "missing guest evidence"):
                runner["verify"]("servo-navigation", log.replace(marker, ""))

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

    def test_profile_end_markers_straddle_a_tar_record_boundary(self):
        data = b"a" * (18 * 512)
        records = [("one", len(data), hashlib.sha256(data).hexdigest(), "url")]
        packed = archive([("archives/one", data)])
        raw = gzip.decompress(packed)
        self.assertEqual(len(raw), 2 * tarfile.RECORDSIZE)
        profile["verify"](io.BytesIO(packed), records)
        for bad in (raw + bytes(512), raw[:-1] + b"x", raw[:tarfile.RECORDSIZE]):
            with self.assertRaises(ValueError):
                profile["verify"](io.BytesIO(gzip.compress(bad)), records)

    def test_profile_archive_checks_all_hashes_before_packing(self):
        records = [("one", 3, hashlib.sha256(b"abc").hexdigest(), "url")]
        item = ("archives/one", b"abc")
        valid = archive([("test.args", b"@profile\tone\n"), item])
        profile["verify"](io.BytesIO(valid), records)
        for data in [valid[:-3], archive([]), archive([item, item]), archive([item, ("../tmp", b"")]),
                     archive([("archives/one", b"def")]), archive([("archives/one", b"extra")])]:
            with self.assertRaises((EOFError, ValueError, tarfile.TarError, OSError)):
                profile["verify"](io.BytesIO(data), records)
