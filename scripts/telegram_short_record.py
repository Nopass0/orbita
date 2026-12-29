"""Continuous offline VGA recording for an extra, unscored Telegram USB boot."""
from contextlib import contextmanager
import json
import socket
import subprocess
import threading
import time

import elf_telegram as tg
import telegram_short_view as view
from gui_fixture import gui


FPS = 12
SECOND = 1_000_000_000
LIMIT = 60 * SECOND
MAX_GAP = SECOND // 2


def encoder(out):
    return ["ffmpeg", "-nostdin", "-hide_banner", "-v", "error", "-n",
            # Have FFmpeg drain the pipe independently of conversion and x264.
            # At most one second of RGB input in the queue (~72 MiB). Do not
            # let the scaler start one thread per visible host CPU.
            "-filter_threads", "1", "-thread_queue_size", str(FPS), "-threads", "1",
            "-f", "rawvideo", "-pix_fmt", "rgb24", "-s:v", "1920x1080",
            "-framerate", str(FPS), "-i", "pipe:0", "-map_metadata", "-1", "-an",
            "-c:v", "libx264", "-preset", "ultrafast", "-threads", "1", "-crf", "18",
            "-pix_fmt", "yuv420p", "-movflags", "+faststart", str(out / "capture.mp4")]


def slot(ns):
    return (ns * FPS + SECOND // 2) // SECOND


def check(data):
    times, frames = data["capture_ns"], data["frames"]
    marks = [data.get(k) for k in ("welcome", "form", "sheet")]
    if (set(data) != {"capture_ns", "frames", "fps", "welcome", "form", "sheet"}
            or type(data["fps"]) is not int or data["fps"] != FPS
            or type(frames) is not int or type(times) is not list or len(times) < 4
            or any(type(n) is not int or not 0 <= n <= LIMIT for n in times)
            or times[0] != 0 or slot(times[-1])+1 != frames
            or any(not 0 < b-a <= MAX_GAP or slot(a) >= slot(b) for a, b in zip(times, times[1:]))
            or any(type(n) is not int or n not in times for n in marks)
            or not 0 < marks[0] < marks[1] < marks[2] <= times[-1]):
        raise ValueError("incomplete or discontinuous video")
    return data


def stream(capture, write, ready, stop, clock=time.monotonic_ns, sleep=time.sleep):
    """Sample guest pixels independently, even during button holds and serial waits."""
    origin = previous = box = None
    stamps, marks = [], {}
    emitted = 0
    while True:
        ending = stop.is_set()
        frame = capture()
        now = clock()
        if origin is None:
            origin = now
        elapsed = now - origin
        if not view.valid(frame):
            raise ValueError("unexpected guest framebuffer size")
        if elapsed > LIMIT or slot(elapsed) < emitted:
            raise ValueError(f"invalid recording slot at {elapsed} ns after {emitted} frames")
        if stamps and elapsed - stamps[-1] > MAX_GAP:
            raise ValueError(f"lost continuous guest framebuffer sampling after {len(stamps)} "
                             f"samples, gap {elapsed - stamps[-1]} ns")
        # Keep the last real sample on screen when a QMP call spans a slot.
        # Never interpolate, retime, or construct motion from milestone files.
        while emitted < slot(elapsed):
            write(previous)
            emitted += 1
        write(frame[2])
        previous = frame[2]
        emitted += 1
        stamps.append(elapsed)
        if box is None:
            box = view.surface(frame, tg.welcome_button(frame))
            if box:
                marks["welcome"] = elapsed
        elif "form" not in marks and view.form(frame, box):
            marks["form"] = elapsed
        elif "form" in marks and "sheet" not in marks and view.panel(frame, box):
            marks["sheet"] = elapsed
        ready.set()
        if ending:
            break
        delay = origin + emitted * SECOND // FPS - clock()
        if delay > 0:
            sleep(delay / SECOND)
    return check(dict(capture_ns=stamps, frames=emitted, fps=FPS, **marks))


def monitor(root, write, ready, stop):
    with socket.socket(socket.AF_UNIX) as client:
        client.settimeout(8)
        client.connect(str(root / "video.qmp"))
        with client.makefile("rb") as reader, client.makefile("wb") as writer:
            qmp = gui["Qmp"](reader, writer)
            path = root / "record.ppm"

            def capture():
                qmp.call("screendump", filename=str(path))
                return gui["read_ppm"](path)

            return stream(capture, write, ready, stop)


@contextmanager
def record(root, out):
    ready, stop = threading.Event(), threading.Event()
    failures, result = [], {}
    with subprocess.Popen(encoder(out), stdin=subprocess.PIPE) as process:
        def worker():
            try:
                result.update(monitor(root, process.stdin.write, ready, stop))
            except Exception as error:
                failures.append(error)
                ready.set()

        thread = threading.Thread(target=worker, daemon=True)
        thread.start()
        try:
            if not ready.wait(15):
                raise TimeoutError("missing initial video frame")
            if failures:
                raise failures[0]
            yield
            stop.set()
            thread.join(20)
            if thread.is_alive():
                raise TimeoutError("video recorder did not stop")
            if failures:
                raise failures[0]
            process.stdin.close()
            if process.wait(timeout=40):
                raise RuntimeError("ffmpeg failed")
            (out / "recording.json").write_text(json.dumps(check(result), indent=2)+"\n")
        finally:
            stop.set()
            if process.poll() is None:
                process.kill()
            thread.join(10)


def verify(out, *, filename="capture.mp4"):
    data = check(json.loads((out / "recording.json").read_text()))
    raw = subprocess.check_output(
        ["ffprobe", "-v", "error", "-threads", "1", "-count_frames", "-show_entries",
         "stream=codec_name,codec_type,width,height,avg_frame_rate,nb_read_frames",
         "-of", "json", str(out / filename)], timeout=60)
    if json.loads(raw)["streams"] != [
            dict(codec_type="video", codec_name="h264", width=1920, height=1080,
                 avg_frame_rate=f"{FPS}/1", nb_read_frames=str(data["frames"]))]:
        raise ValueError("expected one complete silent guest video")
