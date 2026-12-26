"""Check the media smoke's sampling region without starting QEMU."""
from pathlib import Path
import runpy
import struct
import unittest
import tempfile
import wave
import zlib

media = runpy.run_path(str(Path(__file__).with_name("qemu-media-ui.py")))
probe = runpy.run_path(str(Path(__file__).with_name("media_probe.py")))
picture, changed = media["picture"], media["changed"]


class MediaTests(unittest.TestCase):
    def test_still_waits_for_three_consecutive_identical_presented_frames(self):
        blank, previous, photo = b"\0\0", b"\0\xff", b"\xff\0"
        samples = iter([blank, previous, photo, photo, blank, previous, photo, photo, photo])
        frame = media["wait_picture"]("photo", lambda: next(samples),
                                      still=True, wait=lambda _: None)
        self.assertEqual(frame, photo)
        self.assertIsNone(next(samples, None))
        self.assertEqual(media["wait_picture"]("video", lambda: previous), previous)

    def test_still_rejects_an_animation_that_never_stops(self):
        timer = iter(range(20))
        frames = iter([b"\0\xff", b"\xff\0"] * 10)
        with self.assertRaisesRegex(AssertionError, "no stable picture"):
            media["wait_picture"]("photo", lambda: next(frames), still=True,
                                  clock=lambda: next(timer), wait=lambda _: None)


    def test_photo_popup_is_on_the_left_side_of_the_image_above_the_dock(self):
        screen = bytearray(1920 * 1080 * 3)
        before = media["photo_menu"](screen)
        for x, y in ((700, 510), (800, 1030), (640, 790)):
            screen[(y * 1920 + x) * 3] = 255
        self.assertEqual(before, media["photo_menu"](screen))
        screen[(522 * 1920 + 530) * 3] = 255
        self.assertEqual(changed(before, media["photo_menu"](screen)), 1)

    def test_detail_probe_contains_alternating_columns_in_original_resolution(self):
        png = probe["probe_png"]()
        self.assertEqual(struct.unpack_from(">II", png, 16), (2560, 1440))
        data = png.index(b"IDAT")
        size = struct.unpack_from(">I", png, data - 4)[0]
        row = zlib.decompressobj().decompress(png[data+4:data+4+size], 2560 * 3 + 1)
        self.assertEqual(row, b"\0" + (b"\0"*3 + b"\xff"*3)*1280)

    def test_disposable_image_preserves_existing_fat16_package_data(self):
        sectors = 1 + 2*17 + 14 + 4096
        src = bytearray(sectors * 512)
        src[3:11] = b"ORBITA  "
        struct.pack_into("<HBHBH", src, 11, 512, 1, 1, 2, 224)
        struct.pack_into("<H", src, 22, 17)
        struct.pack_into("<I", src, 32, sectors)
        for start in (512, 512*18):
            struct.pack_into("<HHHH", src, start, 0xfff8, 0xffff, 0xffff, 0xffff)
        root = 35 * 512
        src[root:root+3] = b"pkg"
        struct.pack_into("<H", src, root+26, 2)
        directory = root + 14 * 512
        src[directory:directory+11] = b"hello   bin"
        src[directory+512:directory+515] = b"elf"
        result = probe["with_probe"](src)
        fat_size = struct.unpack_from("<H", result, 22)[0] * 512
        self.assertEqual(result[512:512+fat_size], result[512+fat_size:512+2*fat_size])
        self.assertEqual(result[directory+32:directory+43], b"probe   png")
        self.assertEqual(result[directory+512:directory+515], b"elf")
        self.assertEqual(src[directory+32], 0)
        self.assertEqual(result[len(src):len(src)+4], b"\x89PNG")
        for invalid in (result, bytes(1024), b""):
            with self.assertRaises(ValueError):
                probe["with_probe"](invalid)

    def test_decoder_report_is_independent_of_window_timing(self):
        row = "[app] video: decode frames=240 samples=192000 us=800000 max_us=14000 fps=300.0"
        for partial in (row, row[6:] + "\n", "gui " + row[6:] + "\n"):
            self.assertIsNone(media["decoder_report"](partial))
        self.assertEqual(media["decoder_report"](row + "\r\n"),
                         dict(frames=240, samples=192000, elapsed_us=800000,
                              max_us=14000, fps=300.0))

    def test_timing_report_needs_an_app_marker_and_a_complete_line(self):
        row = "[app] video: stats 640x360 speed=1.25 37.5 fps · 35 ms · 74 / 76 · −1"
        for line in (row, row[6:] + "\n", "gui " + row[6:] + "\n"):
            self.assertEqual(media["timing_reports"](line), [])
        self.assertEqual(media["timing_reports"](row + "\r\n" + row),
                         [dict(width=640, height=360, speed=1.25, fps=37.5,
                               max_interval_ms=35, prepared=74, sent=76, skipped=1)])

    def test_chime_has_a_quiet_peak_and_does_not_include_later_loud_audio(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "startup.wav"
            for value in (0, 920, 1500):
                with wave.open(str(path), "wb") as stream:
                    stream.setparams((2, 2, 48000, 0, "NONE", ""))
                    stream.writeframes(value.to_bytes(2, "little") * 24000 + b"\xff\x7f" * 20000)
                end = path.stat().st_size - 40000
                if value == 920:
                    result = media["check_cue"](path, end)
                    self.assertEqual(result, {"peak": 920, "audible_ms": 250})
                else:
                    with self.assertRaises(AssertionError):
                        media["check_cue"](path, end)
                with self.assertRaises(AssertionError):
                    media["check_wave"](path)

    def test_pcm_before_video_does_not_pass_a_silent_playback(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "cue.wav"
            with wave.open(str(path), "wb") as stream:
                stream.setparams((2, 2, 48000, 0, "NONE", ""))
                stream.writeframes(b"\x10\x01"*9000 + b"\0"*32000)
            # 32,000 quiet bytes = 8,000 stereo frames at 48 kHz.
            self.assertEqual(media["check_wave"](path)["longest_quiet_ms"], 166)
            end = path.stat().st_size
            with self.assertRaises(AssertionError):
                media["check_wave"](path, (end-32000, end))

    def test_line_out_rejects_empty_and_silent_dma(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "capture.wav"
            for block in (b"", b"\0" * 20000, b"\x10\x01" * 10000):
                with wave.open(str(path), "wb") as stream:
                    stream.setparams((2, 2, 48000, 0, "NONE", ""))
                    stream.writeframes(block)
                if any(block):
                    media["check_wave"](path)
                else:
                    with self.assertRaises(AssertionError):
                        media["check_wave"](path)

    def test_video_excludes_chrome_timeline_and_background(self):
        screen = bytearray(1920 * 1080 * 3)

        def sample():
            return picture(screen, *media["VIDEO"])

        def paint(x, y):
            i = (y * 1920 + x) * 3
            screen[i:i + 3] = bytes((180, 120, 80))

        before = sample()
        self.assertEqual(len(before), 540 * 273 * 3)
        for p in [(440, 320), (940, 276), (970, 698), (1020, 762)]:
            paint(*p)
        self.assertEqual(before, sample())
        paint(960, 450)
        self.assertEqual(changed(before, sample()), 3)

    def test_motion_requires_visible_change(self):
        self.assertEqual(changed(b"\x00\x04\x20", b"\x08\x06\x19"), 0)
        self.assertEqual(changed(b"\x00\x00\x20", b"\x09\x00\x16"), 2)
        with self.assertRaises(AssertionError):
            changed(b"\x00", b"")

    def test_speed_and_volume_sample_the_live_buttons_and_exclude_timeline(self):
        screen = bytearray(1920 * 1080 * 3)
        for field, point in [("SPEED", (603, 744)), ("VOLUME", (1260, 677))]:
            def sample():
                return media["region"](screen, media[field])
            before = sample()
            screen[(media["TIMELINE_Y"] * 1920 + point[0]) * 3] = 200
            self.assertEqual(sample(), before)
            screen[(point[1] * 1920 + point[0]) * 3] = 200
            self.assertEqual(changed(sample(), before), 1)

    def test_paused_label_must_extend_past_seeking_and_stop_before_codec_info(self):
        screen = bytearray(1920 * 1080 * 3)
        for end, expected in [(860, False), (900, True), (962, False)]:
            for y in (675, 676):
                for x in range(785, end):
                    screen[(y * 1920 + x) * 3 + 1] = 210
            self.assertEqual(media["paused_label"](screen), expected)


if __name__ == "__main__":
    unittest.main()
