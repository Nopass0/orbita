"""Optional, silent QMP screen recording of fixed public navigations.

Record independently of the page's result. These samples are for diagnosis,
never a playback or timing oracle. A failed page still has a useful clip.
"""
import contextlib
import subprocess
import tempfile
import threading
import time
from pathlib import Path


class FrameStream:
    """Resample monotonic captures by holding the most recent actual pixels."""

    def __init__(self, write, fps=4, limit_s=360):
        self.write = write
        self.fps = fps
        self.limit = fps * limit_s
        self.start = None
        self.frames = 0
        self.last = None
        self.previous = None

    def sample(self, stamp, rgb):
        if self.last is not None and stamp < self.last:
            raise ValueError("non-monotonic recording")
        self.last = stamp
        if self.start is None:
            self.start = stamp
        slot = int((stamp - self.start) * self.fps)
        while self.frames < min(self.limit, slot):
            self.write(self.previous)
            self.frames += 1
        if self.frames == slot and self.frames < self.limit:
            self.write(rgb)
            self.frames += 1
        self.previous = rgb
        return self.frames < self.limit


class SharedQmp:
    """Serialize the request and its entire reply on the same QMP connection."""

    def __init__(self, qmp):
        self._qmp = qmp
        self._lock = threading.Lock()
        self.truncated = False

    def call(self, *args, **kwargs):
        with self._lock:
            return self._qmp.call(*args, **kwargs)


def validate(options):
    """Do not allow an arbitrary URL, extra target, phone or configured proxy."""
    if (not (options.watch_pages or options.origins)
            or options.origin_site not in ("youtube", "twitch")
            or options.phone or options.proxy or options.ca or options.domain):
        raise ValueError("record a single fixed, direct public desktop navigation")


def encoder(path, fps, *, portrait=False):
    size, output = ("480x1040", "480:1040") if portrait else ("1920x1080", "1280:720")
    return [
        "ffmpeg", "-hide_banner", "-loglevel", "error", "-nostdin", "-n",
        "-f", "rawvideo", "-pix_fmt", "rgb24", "-s:v", size,
        "-framerate", str(fps), "-i", "pipe:0", "-an", "-vf", "scale=" + output,
        "-c:v", "libx264", "-preset", "veryfast", "-threads", "1", "-crf", "19",
        "-pix_fmt", "yuv420p", "-movflags", "+faststart", str(path),
    ]


@contextlib.contextmanager
def recording(qmp, out, read_ppm, *, limit_s=360, portrait=False):
    """Use a fresh file and preserve navigation errors after closing the MP4."""
    if type(limit_s) is not int or not 1 <= limit_s <= 1200:
        raise ValueError("recording budget must be between 1 and 1200 seconds")
    if type(portrait) is not bool:
        raise ValueError("unknown guest display")
    size = (480, 1040) if portrait else (1920, 1080)
    channel = SharedQmp(qmp)
    finished = threading.Event()
    errors = []
    target = Path(out) / "navigation.mp4"
    if target.exists():
        raise FileExistsError(target)
    with tempfile.TemporaryDirectory(dir=out) as work:
        frame = Path(work).resolve() / "screen.ppm"
        staged = frame.with_name("capture.mp4")
        fps = 4
        with subprocess.Popen(encoder(staged, fps, portrait=portrait), stdin=subprocess.PIPE) as process:
            stream = FrameStream(process.stdin.write, fps, limit_s=limit_s)

            def sample():
                try:
                    while True:
                        before = time.monotonic()
                        channel.call("screendump", filename=str(frame))
                        width, height, rgb = read_ppm(frame)
                        if (width, height) != size or len(rgb) != 3 * width * height:
                            raise ValueError("unexpected guest display or incomplete pixels")
                        if not stream.sample(time.monotonic(), rgb):
                            channel.truncated = True
                            break
                        if finished.wait(max(0, 1 / fps - (time.monotonic() - before))):
                            break
                except Exception as exc:
                    errors.append(exc)

            recorder = threading.Thread(target=sample, name="public-navigation")
            recorder.start()
            try:
                yield channel
            finally:
                finished.set()
                recorder.join()
                process.stdin.close()
                code = process.wait(timeout=30)
                if errors:
                    raise RuntimeError("could not record the guest display") from errors[0]
                if code or not stream.frames or not staged.stat().st_size:
                    raise RuntimeError("incomplete public navigation movie")
                # Refuse to replace an earlier run, including a concurrent one.
                target.hardlink_to(staged)
                print(f"BROWSER_NAVIGATION_RECORDED frames={stream.frames} fps={fps}", flush=True)
