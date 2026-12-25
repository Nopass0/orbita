"""Exercise output-only VM options without starting a host audio backend."""
from pathlib import Path
import argparse
import subprocess
import sys
import unittest
from unittest.mock import patch

try:
    import orbita_devices as devices
except ModuleNotFoundError:
    from scripts import orbita_devices as devices

HERE = Path(__file__).resolve().parent


class AudioOptions(unittest.TestCase):
    def test_opt_in_and_driver_selection(self):
        parser = argparse.ArgumentParser()
        devices.audio_option(parser)
        self.assertEqual(devices.audio_args(parser.parse_args([]).audio, False), [])
        for host, backend in (("linux", "alsa"), ("darwin", "coreaudio"), ("win32", "dsound")):
            with patch.object(sys, "platform", host):
                option = parser.parse_args(["--audio"]).audio
                arg = devices.audio_args(option, False)
                self.assertTrue(arg[1].startswith(backend + ","))
                self.assertTrue(devices.audio_args(option, True)[1].startswith("none,"))

    def test_no_microphone_or_external_driver_parameters(self):
        for backend in devices.AUDIO_DRIVERS:
            for arm in [False, True]:
                for smoke in [False, True]:
                    args = devices.audio_args([backend], smoke, arm=arm)
                    self.assertEqual(args[0::2], ["-audiodev", "-device"])
                    self.assertEqual(args[1].split(","),
                                     ["none" if smoke else backend, "id=pcm", "in.voices=0",
                                      "out.voices=1", "out.frequency=48000", "out.channels=2", "out.format=s16"])
                    self.assertEqual(args[3], "virtio-sound-device,streams=1,audiodev=pcm"
                                     if arm else "AC97,audiodev=pcm")
        for choice in [["alsa", "pa"], ["wav"], ["alsa,in.voices=1"], ["pa,server=host"], [""]]:
            with self.assertRaises(ValueError):
                devices.audio_args(choice, False)

    def test_both_launchers_reject_repeats_and_unsupported_devices(self):
        for script, profile in [("orbita_arm.py", []), ("qemu-bundle.py", ["phone"])]:
            for options in [["--audio=alsa", "--audio=pa"], ["--audio=alsa,in.voices=1"]]:
                result = subprocess.run([sys.executable, "-B", str(HERE / script), *profile, *options],
                                        capture_output=True, text=True, timeout=5)
                self.assertEqual(result.returncode, 2)
                self.assertIn("--audio", result.stderr)
            if profile:
                for options in [["--audio", "server"], ["server", "--audio"]]:
                    result = subprocess.run([sys.executable, "-B", str(HERE / script), *options],
                                            capture_output=True, text=True, timeout=5)
                    self.assertEqual(result.returncode, 2)
                    self.assertIn("use one --audio option on desktop or phone", result.stderr)


if __name__ == "__main__":
    unittest.main()
