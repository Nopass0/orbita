"""Encode the procedural scene and its eight-second bell loop.

Build the renderer with cargo build --release --example make_demo.
Use --renderer with the binary's path when using a shared Cargo target.
"""
import argparse
from math import exp, sin, tau
from pathlib import Path
import struct
import subprocess
from tempfile import TemporaryDirectory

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


def hd_fixture(ffmpeg, path):
    """720p matrix and 48 kHz stereo test. Repeat four constant color bands."""
    planes = [([63, 173, 32, 235], 320, 720),
              ([102, 42, 240, 128], 160, 360),
              ([240, 26, 118, 128], 160, 360)]
    frame = b"".join(b"".join(bytes([v]) * w for v in values) * h
                     for values, w, h in planes)
    subprocess.run([
        ffmpeg, "-loglevel", "error", "-y", "-threads", "1", "-filter_threads", "1",
        "-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", "1280x720",
        "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709",
        "-color_range", "tv", "-i", "pipe:0",
        "-f", "lavfi", "-i", "sine=frequency=660:sample_rate=48000:duration=0.2",
        "-vf", "tpad=stop_mode=clone:stop=4", "-c:v", "libx264", "-profile:v", "baseline",
        "-qp", "4", "-refs", "1", "-threads", "1", "-colorspace", "bt709",
        "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv",
        "-c:a", "aac", "-ar", "48000", "-ac", "2", "-b:a", "96k",
        "-movflags", "+write_colr", path,
    ], input=frame, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ffmpeg", default="ffmpeg")
    parser.add_argument("--renderer", type=Path,
                        default=assets.parent / "target/release/examples/make_demo")
    parser.add_argument("--width", type=int, choices=range(160, 1281, 32), default=640)
    parser.add_argument("--fps", type=int, choices=range(1, 61), default=30)
    parser.add_argument("--output", type=Path, default=assets / "orbit.mp4")
    parser.add_argument("--fixtures", action="store_true", help="also rebuild the B-frame and 720p test streams")
    args = parser.parse_args()
    width, fps = args.width, args.fps
    ffmpeg = args.ffmpeg
    pcm = b"".join(struct.pack("<h", sample(n / rate)) for n in range(8 * rate))
    args.output.parent.mkdir(parents=True, exist_ok=True)
    # The child writes a bounded pipe. Never collect the complete RGB movie.
    with TemporaryDirectory(dir=args.output.parent) as tmp:
        sound = Path(tmp) / "track.pcm"
        sound.write_bytes(pcm)
        movie = Path(tmp) / "out.mp4"
        with subprocess.Popen([args.renderer, "--rgb", str(width), str(fps)],
                              stdout=subprocess.PIPE) as render:
            assert render.stdout is not None
            with render.stdout:
                subprocess.run([
                    ffmpeg, "-loglevel", "error", "-threads", "1", "-filter_threads", "1",
                    "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{width}x{width*9//16}",
                    "-framerate", str(fps), "-i", "pipe:0",
                    "-f", "s16le", "-ar", str(rate), "-ac", "1", "-i", sound,
                    "-c:v", "libx264", "-profile:v", "baseline", "-pix_fmt", "yuv420p",
                    "-vf", "scale=in_range=full:out_range=tv:out_color_matrix=bt601",
                    "-color_range", "tv", "-crf", "18", "-g", "15", "-refs", "1",
                    "-threads", "1", "-c:a", "aac", "-b:a", "56k", "-movflags", "+faststart",
                    movie,
                ], stdin=render.stdout, check=True)
            if render.wait() != 0:
                raise RuntimeError("incomplete scene")
        movie.replace(args.output)
    if not args.fixtures:
        return
    hd_fixture(ffmpeg, assets / "hd-bars.mp4")
    # The compact AVI and this reordered stream are independent test inputs.
    base = [ffmpeg, "-loglevel", "error", "-y", "-i", assets / "orbit.avi"]
    # Compact reordered stream for presentation-order and random-seek tests.
    subprocess.run([*base, "-frames:v", "15", "-vf", "scale=160:90",
                    "-c:v", "libx264", "-pix_fmt", "yuv420p", "-bf", "2", "-refs", "3",
                    "-x264-params", "b-adapt=0", "-threads", "1", assets / "reordered.mp4"],
                   check=True)


if __name__ == "__main__":
    main()
