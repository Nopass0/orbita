#!/usr/bin/env python3
"""Check AV1 and VP9 pixels, seek, touch and VirtIO Sound on a real ARM64 guest.

Only the repository's non-musical test charts are used. The temporary disk
and PCM sink are private to this process. No microphone or host audio output
is opened. Requires the verifier, FFmpeg, Pillow and a VirtIO Sound QEMU.
"""
from io import BytesIO
from pathlib import Path
import runpy
import subprocess
from tempfile import TemporaryDirectory
import time
from zlib import crc32

from PIL import Image

from arm_fixture import Guest, arguments, arm, parse, require

HERE = Path(__file__).resolve().parent
FIXTURES = HERE.parent / "crates/orbita-ui/src/apps/video/fixtures"
sound = runpy.run_path(str(HERE / "qemu-arm-audio.py"))


def reference(codec, container):
    """Decode without Orbita. Apply the specified integer BT.601 matrix for CRC comparison."""
    path = FIXTURES / f"chart-{codec}.{container}"
    raw = subprocess.check_output([
        "ffmpeg", "-nostdin", "-loglevel", "error", "-threads", "1", "-i", str(path),
        "-map", "0:v:0", "-pix_fmt", "yuv420p", "-f", "rawvideo", "-",
    ], timeout=30)
    pixels = 96 * 64
    frame_bytes = 3 * pixels // 2
    require(len(raw) == frame_bytes * 12, "expected 12 reference frames at 96x64")
    sums = {}
    for index in (0, 6):
        start = frame_bytes * index
        rgb = bytearray()
        for i, value in enumerate(raw[start:start + pixels]):
            offset = start + pixels + i // 192 * 48 + i % 96 // 2
            y = 298 * (value - 16) + 128
            u, v = raw[offset] - 128, raw[offset + pixels // 4] - 128
            for chroma in (409 * v, -100 * u - 208 * v, 516 * u):
                rgb.append(min(255, max(0, (y + chroma) >> 8)))
        sums[index] = crc32(rgb)
    return sums


def chart(rgb):
    # Distinguish the saturated test card from Home, a console or a
    # loading spinner. Exact RGB verification uses the saved PNG below.
    vivid = 0
    for y in range(393, 644, 12):
        for x in range(22, 458, 12):
            i = 3 * (y * 480 + x)
            pixel = rgb[i:i+3]
            vivid += max(pixel) - min(pixel) > 95
    return vivid > 160


def exercise(args, root):
    codec, container = args.codec, args.container
    name = ("av" if codec == "av1" else "vp") + ("a.mp4" if container == "mp4" else "o.webm")
    expected = reference(codec, container)
    subprocess.run([args.verifier.resolve(), "seed-modern-video", root / "phone.img"],
                   check=True, timeout=30)
    devices = (
        "-audiodev", "wav,id=sink,path=guest.wav,in.voices=0,out.voices=1,out.frequency=48000,out.channels=2,out.format=s16",
        "-device", "virtio-sound-device,streams=1,audiodev=sink",
    )
    with arm["boot"](args, root, "playback", devices=devices) as phone:
        guest = Guest(args, root, phone)
        p = guest.phone
        p.wait_for("ARM64 VirtIO Sound PCM 48000 Hz stereo")
        p.settle()
        arm["mobile"]["developer_page"](p, enable=True, prefix="video-")
        guest.key("ctrl", "alt", "t")
        p.frame("console", sound["prompt"])
        guest.line("open video /home/user/" + name)
        p.frame("opened", chart)
        guest.key("ctrl", "left")
        p.settle()
        guest.key("home")

        def verify(frame, seq):
            p.settle(2)
            screen = p.frame(f"paused-{frame}", chart)
            guest.key("ctrl", "s")
            path = f"/home/user/Изображения/Frame-{seq}.png"
            png = guest.expect(path, lambda data: data.startswith(b"\x89PNG") and data.endswith(b"IEND\xaeB\x60\x82"))
            with Image.open(BytesIO(png)) as bitmap:
                require(bitmap.size == (96,64) and bitmap.format == "PNG", "wrong saved image")
                got = crc32(bitmap.convert("RGB").tobytes())
            require(got == expected[frame], f"frame {frame} CRC {got:#010x}, expected {expected[frame]:#010x}")
            print(f"verified frame {frame} RGB CRC {got:#010x}", flush=True)
            return screen

        first = verify(0, 1)
        guest.key("right")
        second = verify(6, 2)
        require(arm["mobile"]["fraction"](first, second, (10, 390, 470, 620), 30) > 0.035,
                "the ARM scanout did not change on seek")
        # Keep the short chart running even on an oversubscribed TCG host.
        guest.key("l")
        p.settle()
        wav = root / "guest.wav"
        begin = wav.stat().st_size
        p.tap(240, 520)
        deadline = time.monotonic() + 75
        while time.monotonic() < deadline:
            time.sleep(.3)
            require(p.proc.poll() is None, "guest terminated during playback")
            count = sound["audio"]["audio_windows"](wav, begin)
            if count >= 8:
                break
        else:
            p.frame("no-audio")
            raise TimeoutError("no audible PCM after touch")
        p.frame("playing", chart)
        guest.key("ctrl", "left")
        p.settle()
        time.sleep(.7)
        begin = wav.stat().st_size
        time.sleep(1.7)
        require(not sound["audio"]["audio_windows"](wav, begin), "PCM did not stop on pause")
        trace = p.log.read_text(errors="replace")
        for marker in ("ARM64 panic", "ARM64 fault", "disk error", "incomplete", "flushed=false", "VirtIO Sound disabled"):
            require(marker not in trace, f"unexpected ARM marker {marker}")
        p.wait_for("ARM64 VirtIO Sound acknowledged")
        print(f"ARM64_VIDEO_PASS {codec} {container} {args.ram}MiB {count} PCM windows", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--codec", choices=("av1", "vp9"), default="av1")
    parser.add_argument("--container", choices=("mp4", "webm"), default="mp4")
    with TemporaryDirectory(prefix="orbita-arm-video-") as folder:
        exercise(parse(parser), Path(folder))
