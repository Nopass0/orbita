"""Test FFmpeg reference detection and rejection rules. No guest or network."""
from pathlib import Path
import subprocess
import tempfile
from unittest import TestCase, main
import wave

from PIL import Image

from web_local_player import (Box, DESKTOP, audio_evidence, identify, locate,
                              reference_frames, verify_stages, viewer)

ROOT = Path(__file__).resolve().parents[1]


class OfflinePlayerTests(TestCase):
    @classmethod
    def setUpClass(cls):
        cls.frames = reference_frames(ROOT)
        cls.refs = [Box(0, 0, 96, 64).sample(image) for image in cls.frames]

    def test_reference_crops_identify_each_frame_at_both_sizes(self):
        for width, height in ((328, 219), (786, 524)):
            canvas = Image.new("RGB", DESKTOP, (82, 121, 213))
            x, y = (1042, 608) if width == 328 else (539, 315)
            if width == 786:
                canvas.paste((0, 0, 0), (482, 315, 1382, 839))
            for i, image in enumerate(self.frames):
                canvas.paste(image.resize((width, height), Image.Resampling.BILINEAR), (x, y))
                if i == 0:
                    box, first = locate(canvas, self.refs, floating=width == 328)
                    self.assertEqual(first[0], 0)
                    self.assertIsNone(locate(canvas, self.refs, floating=width != 328))
                    if width == 786:
                        panel = viewer(canvas, box)
                        self.assertEqual((panel.x, panel.right), (482, 1382))
                        self.assertLessEqual(abs(panel.bottom - 839), 4)
                self.assertEqual(identify(canvas, box, self.refs)[0], i)

    def test_wrong_or_missing_frames_cannot_pass(self):
        blank = Image.new("RGB", DESKTOP)
        self.assertIsNone(locate(blank, self.refs, floating=True))
        self.assertIsNone(identify(blank, Box(500, 200, 786, 524), self.refs))
        self.assertIsNone(identify(blank, Box(-1, 200, 786, 524), self.refs))
        with self.assertRaises(ValueError):
            locate(Image.new("RGB", (96, 64)), self.refs, floating=False)
        with self.assertRaises(ValueError):
            viewer(blank, Box(539, 315, 786, 524))

    def test_pause_restore_and_motion_are_independent(self):
        ok = dict(ready=0, volume=0, motion=1, paused=2, held=2, rewound=0, floating=0,
                  scrubbed=6, restored=6, resumed=8, final=11)
        verify_stages(ok, 900)
        for stage, value in (("motion", 0), ("paused", 11), ("held", 3), ("rewound", 2),
                             ("floating", 1), ("scrubbed", 0), ("restored", 0),
                             ("resumed", 6), ("resumed", 11), ("final", 8)):
            with self.assertRaises(ValueError):
                verify_stages({**ok, stage: value}, 900)
        with self.assertRaises(ValueError):
            verify_stages(ok, 20)
        with self.assertRaises(ValueError):
            verify_stages({}, 900)

    def test_pcm_is_bounded_and_matches_the_actual_reference_samples(self):
        src = ROOT / "crates/orbita-ui/src/apps/video/fixtures/chart-vp9.webm"
        data = subprocess.check_output([
            "ffmpeg", "-v", "error", "-nostdin", "-threads", "1", "-i", str(src),
            "-map", "0:a:0", "-ac", "2", "-ar", "48000", "-f", "s16le", "-threads", "1", "pipe:1",
        ], timeout=30)
        self.assertEqual(len(data), 2 * 48000 * 4)
        with tempfile.TemporaryDirectory() as tmp:
            wav = Path(tmp) / "chart.wav"
            with wave.open(str(wav), "wb") as out:
                out.setparams((2, 2, 48000, 0, "NONE", "not compressed"))
                out.writeframes(data + bytes(len(data)))
            halfway = 44 + len(data) // 2
            for n, (start, stop, pitch) in enumerate(((44, halfway, (5, 7)),
                                                       (halfway, wav.stat().st_size, (7, 10)))):
                path = Path(tmp) / f"slice-{n}.wav"
                result = audio_evidence(wav, start, stop, pitch, path)
                self.assertLessEqual(result["duration_ms"], 2000)
                self.assertLessEqual(result["bytes"], 384044)
                self.assertGreater(min(c["matching"] for c in result["channels"]), 25)
                begin = 44 + 4 * result["ac97_start_frame"]
                self.assertEqual(path.read_bytes()[44:], wav.read_bytes()[begin:begin + result["bytes"] - 44])
                with self.assertRaises(FileExistsError):
                    audio_evidence(wav, start, stop, pitch, path)
            for start, stop in ((44, halfway), (44 + len(data), wav.stat().st_size),
                                (0, 44), (halfway, halfway), (44, wav.stat().st_size + 1)):
                with self.assertRaises(ValueError):
                    audio_evidence(wav, start, stop, (8, 10), Path(tmp) / "invalid.wav")
            self.assertFalse((Path(tmp) / "invalid.wav").exists())


if __name__ == "__main__":
    main()
