"""Evidence for the offline Orbita browser chart. No network or player code."""
from array import array
from dataclasses import dataclass
import hashlib
from pathlib import Path
import subprocess
import sys
import wave

from PIL import Image, ImageChops


SOURCE = "3f452608e0562914eb616ccdfe5f09deb645108154f4a279fad17488fa1a232f"
FILE = "/home/user/vpo.webm"
DESKTOP = (1920, 1080)


def reference_frames(root):
    """Independent FFmpeg decode of exactly the file in seed-modern-video."""
    source = Path(root) / "crates/orbita-ui/src/apps/video/fixtures/chart-vp9.webm"
    if hashlib.sha256(source.read_bytes()).hexdigest() != SOURCE:
        raise ValueError("the local chart has changed")
    raw = subprocess.check_output([
        "ffmpeg", "-nostdin", "-v", "error", "-threads", "1", "-i", str(source),
        "-map", "0:v:0", "-pix_fmt", "rgb24", "-f", "rawvideo", "-threads", "1", "pipe:1",
    ], timeout=30)
    size = 96 * 64 * 3
    if len(raw) != 12 * size:
        raise ValueError("unexpected chart dimensions or duration")
    return [Image.frombytes("RGB", (96, 64), raw[i:i + size]) for i in range(0, len(raw), size)]


@dataclass(frozen=True)
class Box:
    x: int
    y: int
    width: int
    height: int

    @property
    def center(self):
        return self.x + self.width // 2, self.y + self.height // 2

    @property
    def right(self):
        return self.x + self.width

    @property
    def bottom(self):
        return self.y + self.height

    def sample(self, image):
        # Stay between the PiP controls and clear of the pointer. The
        # FFmpeg chart changes in these rows on every frame.
        top = self.y + round(22 * self.height / 64)
        end = self.y + round(44 * self.height / 64)
        return image.crop((self.x, top, self.right, end)).resize(
            (24, 8), Image.Resampling.BOX).tobytes()


def references(root):
    return [Box(0, 0, 96, 64).sample(im) for im in reference_frames(root)]


def identify(frame, box, expected):
    """Never choose the nearest wrong frame from an arbitrary screen."""
    if (box.width < 152 or box.height < 100 or box.x < 0 or box.y < 0
            or box.right > frame.width or box.bottom > frame.height):
        return None
    data = box.sample(frame)
    scores = sorted((sum(abs(x - y) for x, y in zip(data, ref, strict=True)) / len(ref), i)
                    for i, ref in enumerate(expected))
    (error, idx), (other, _) = scores[:2]
    if error > 8 or other - error < 1:
        return None
    return idx, round(error, 3)


def runs(values, threshold):
    begin = None
    for i, value in enumerate(values):
        if value >= threshold:
            if begin is None:
                begin = i
        elif begin is not None:
            yield begin, i
            begin = None
    if begin is not None:
        yield begin, len(values)


def stripes(frame):
    """Propose first-frame rectangles from the physical yellow and red bars."""
    red, green, blue = frame.split()
    yellow = ImageChops.subtract(ImageChops.darker(red, green), blue).point(lambda v: 255 if v > 170 else 0)
    crimson = ImageChops.subtract(red, ImageChops.lighter(green, blue)).point(lambda v: 255 if v > 155 else 0)
    cols = yellow.resize((frame.width, 1), Image.Resampling.BOX).tobytes()
    for left, center in runs(cols, 8):
        span = center - left
        if span < 30 or span > 230:
            continue
        rows = yellow.crop((left + 4, 0, center - 4, frame.height)).resize(
            (1, frame.height), Image.Resampling.BOX).tobytes()
        for high, low in runs(rows, 192):
            if low - high < span * 0.65:
                continue
            stripe = crimson.crop((0, high + 2, center, (low + high) // 2))
            above = stripe.resize((center, 1), Image.Resampling.BOX).tobytes()
            for x, end in runs(above, 185):
                if 0.75 * span < end - x < 1.25 * span and 2.8 * span < center - x < 3.25 * span:
                    width = (center - x) * 2
                    height = round(width * 2 / 3)
                    yield Box(x, high - round(height * 38 / 64), width, height)


def locate(frame, refs, *, floating):
    if frame.size != DESKTOP:
        raise ValueError("expected 1920x1080 scanout")
    found = []
    for box in stripes(frame):
        if not (310 <= box.width <= 333 if floating else 525 <= box.width <= 1200):
            continue
        measured = identify(frame, box, refs)
        if measured and measured[0] == 0:
            found.append((box, measured))
    if len(found) == 1:
        return found[0]
    return None


def viewer(frame, chart):
    """Recover the full native control width, including black side bars."""
    sides = []
    for start, step in ((chart.x - 8, -1), (chart.right + 7, 1)):
        widths = []
        for offset in (20, 27, 34, 41, 48):
            y = chart.y + round(chart.height * offset / 64)
            edge = start
            while (0 <= edge < frame.width and abs(edge - start) < 240
                   and max(frame.getpixel((edge, y))) <= 12):
                edge += step
            widths.append(abs(edge - start) + 7)
        sides.append(sorted(widths)[2])
    left, right = sides
    result = Box(chart.x - left, chart.y, chart.width + left + right, chart.height)
    if (min(left, right) < 8 or abs(left - right) > 9 or result.x < 0 or result.right > frame.width
            or not (810 <= result.width <= 1000 and 420 <= chart.height <= 610)):
        raise ValueError("unexpected browser viewer or letterbox geometry")
    return result


def verify_stages(stages, hold_ms):
    """Distinct frames before a real stop, then two independent seek/restore checks."""
    if set(stages) != {"ready", "volume", "motion", "paused", "held", "rewound", "floating",
                       "scrubbed", "restored", "resumed", "final"}:
        raise ValueError("missing offline player stages")
    if not (1 <= stages["motion"] <= stages["paused"] < 11
            and stages["paused"] == stages["held"] and 700 <= hold_ms <= 65_000):
        raise ValueError("motion or pause unproved")
    if any(stages[name] != 0 for name in ("ready", "volume", "rewound", "floating")):
        raise ValueError("rewind or picture-in-picture unproved")
    if not (stages["scrubbed"] == stages["restored"] == 6 < stages["resumed"] < stages["final"] == 11):
        raise ValueError("seek in the mini-player or playback after Escape unproved")


def audio_evidence(wav, start, stop, pitch, output):
    """Check only complete frames emitted by AC97 inside the selected interval."""
    if not 44 <= start < stop <= wav.stat().st_size or stop - start > 8 * 1024 * 1024:
        raise ValueError("missing or invalid AC97 interval")
    with wav.open("rb") as f:
        h = f.read(44)
        if (h[:4] != b"RIFF" or h[8:16] != b"WAVEfmt " or h[20:24] != b"\x01\0\x02\0"
                or h[24:28] != (48000).to_bytes(4, "little")
                or h[32:40] != b"\x04\0\x10\0data"):
            raise ValueError("expected stereo 48 kHz 16-bit PCM")
        first = (start + 3) // 4 * 4
        f.seek(first)
        raw = f.read(max(0, stop // 4 * 4 - first))
    samples = array("h")
    samples.frombytes(raw)
    if sys.byteorder == "big":
        samples.byteswap()
    # Keep a contiguous slice of actual AC97 output, without gain changes,
    # time stretching, silence insertion or substituting the reference.
    def window(track):
        if max(track) <= 50 or min(track) >= -50:
            return None
        up = sum(x < 0 <= y for x, y in zip(track, track[1:]))
        return pitch[0] <= up <= pitch[1]

    valid_start = None
    for i in range(0, len(samples) - 1919, 1920):
        if all(window(samples[i + c:i + 1920:2]) for c in (0, 1)):
            valid_start = i
            break
    if valid_start is None:
        raise ValueError("missing chart pitch in stereo AC97 audio")
    # Preserve one window before the first match, at most two seconds per
    # action. No host audio or unrelated preboot samples are copied.
    offset = max(0, valid_start - 1920)
    clip = samples[offset:offset + 2 * 48_000 * 2]
    evidence = []
    for c in (0, 1):
        blocks = [window(clip[i + c:i + 1920:2]) for i in range(0, len(clip) - 1919, 1920)]
        heard = sum(b is not None for b in blocks)
        valid = sum(b is True for b in blocks)
        if valid < 3 or valid * 2 <= heard:
            raise ValueError(f"AC97 pitch did not follow chart: {valid} of {heard} audible windows")
        evidence.append({"audible": heard, "matching": valid})
    with output.open("xb") as target, wave.open(target, "wb") as w:
        w.setparams((2, 2, 48000, 0, "NONE", "not compressed"))
        w.writeframes(raw[2 * offset:2 * (offset + len(clip))])
    return dict(window_ms=20, crossings=list(pitch), channels=evidence,
                file=output.name, bytes=output.stat().st_size, rate=48_000,
                frames=len(clip) // 2, duration_ms=round(len(clip) / 96, 3),
                ac97_start_frame=(first - 44) // 4 + offset // 2)
