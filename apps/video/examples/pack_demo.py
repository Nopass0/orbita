"""Encode the original generated Orbit.avi and an eight-second bell loop."""
import argparse
from math import exp, sin, tau
from pathlib import Path
import struct
import subprocess

assets = Path(__file__).resolve().parents[1] / "assets"
rate = 24000


def sample(t):
    # Looping arpeggio, blending the tails of notes across the loop point.
    notes = [62, 69, 73, 76, 59, 66, 69, 74, 55, 62, 69, 71, 57, 64, 68, 71]
    value = 0
    for n, midi in enumerate(notes):
        dt = (t - n * .5) % 8
        phase = tau * 440 * 2 ** ((midi - 69) / 12) * dt
        tone = sin(phase) + .24 * sin(phase * 2) + .11 * sin(phase * 3)
        if n % 4 == 0:
            tone += .6 * sin(phase * .5)
        value += tone * (1 - exp(-50 * dt)) * exp(-2.8 * dt)
    return max(-32768, min(32767, round(7600 * value)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ffmpeg", default="ffmpeg")
    ffmpeg = parser.parse_args().ffmpeg
    pcm = b"".join(struct.pack("<h", sample(n / rate)) for n in range(8 * rate))
    base = [ffmpeg, "-loglevel", "error", "-y", "-i", assets / "orbit.avi"]
    subprocess.run([*base, "-f", "s16le", "-ar", str(rate), "-ac", "1", "-i", "pipe:0",
                    "-c:v", "libx264", "-profile:v", "baseline", "-pix_fmt", "yuv420p",
                    "-vf", "scale=in_range=full:out_range=tv", "-color_range", "tv",
                    "-crf", "24", "-g", "15", "-refs", "1", "-threads", "1",
                    "-c:a", "aac", "-b:a", "56k", "-movflags", "+faststart",
                    assets / "orbit.mp4"], input=pcm, check=True)
    # Compact reordered stream for presentation-order and random-seek tests.
    subprocess.run([*base, "-frames:v", "15", "-vf", "scale=160:90",
                    "-c:v", "libx264", "-pix_fmt", "yuv420p", "-bf", "2", "-refs", "3",
                    "-x264-params", "b-adapt=0", "-threads", "1", assets / "reordered.mp4"],
                   check=True)


if __name__ == "__main__":
    main()
