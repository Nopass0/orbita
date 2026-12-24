#!/usr/bin/env python3
"""Exercise audio-only decoding, the mixer and Home on a disposable OrbitaFS image.

Only the non-musical chart and Spiral test signals shipped with the repository
are used. QEMU emits temporary PCM to a file, never to host speakers.
"""
from pathlib import Path
import runpy

from gui_fixture import actions, arguments, gui, run

HERE = Path(__file__).resolve().parent
mobile = runpy.run_path(str(HERE / "qemu-mobile.py"))
audio_windows = runpy.run_path(str(HERE / "qemu-hls.py"))["audio_windows"]


def check(qmp, out, root, verifier, *, phone):
    serial = root / "serial.log"
    wav = root / "guest.wav"
    key, command, desktop_shot, _ = actions(qmp, out, root, verifier, "audio")
    if phone:
        p = mobile["Phone"](qmp, out, root)
        p.frame("home")
        mobile["developer_page"](p, enable=True, prefix="audio-")
    else:
        gui["wait_ready"](serial, "software", 110)
    boot = serial.read_text(errors="replace")
    if "audio output = AC97 PCM 48000 Hz stereo" not in boot:
        raise RuntimeError("AC97 not available")
    if phone != ("phone shell ready" in boot):
        raise RuntimeError("use --phone for the phone EFI")

    def wait(n=2):
        gui["wait_for_gui_cycles"](serial, n, timeout=90)

    def shot(name):
        if phone:
            wait()
            return p.frame("audio-" + name)
        return desktop_shot(name)[2]

    def listen(name, *, audible):
        # Measure after the transition and the hardware FIFO drain. The
        # clock is the number of guest updates, independent of TCG speed.
        wait()
        start = wav.stat().st_size
        wait(3 if audible else 2)
        windows = audio_windows(wav, start)
        print(f"{name}: {windows} matching PCM windows", flush=True)
        if audible and windows < 10:
            raise RuntimeError(f"no sustained playback during {name}")
        if not audible and windows != 0:
            raise RuntimeError(f"stale PCM during {name}")

    def open_recording(path):
        key("ctrl", "alt", "t")
        wait()
        command("open video /home/user/" + path)
        wait()
        key("end")
        wait(1)
        key("home")
        wait(1)
        key("l")  # Repeat the short, two-second test recording.
        wait(1)

    open_recording("chart.mp3")
    before = shot("paused")
    listen("initial pause", audible=False)
    key("spc")
    running = shot("playing")
    listen("mp3", audible=True)
    if running == before:
        raise RuntimeError("transport never changed after play")
    key("g")
    album = shot("library")
    if album == running:
        raise RuntimeError("native audio library did not open")
    listen("library in foreground", audible=True)

    if phone:
        p.swipe(236, 1035, 237, 650)
        shot("background")
        listen("home", audible=True)
        p.swipe(428, 18, 418, 730)
        on = shot("controls")
        p.tap(298, 187)
        off = shot("controls-paused")
        if mobile["fraction"](on, off, (260, 150, 336, 230), 30) < 0.008:
            raise RuntimeError("play/pause glyph did not change")
        listen("pause from control center", audible=False)
        p.tap(298, 187)
        listen("resume from control center", audible=True)
        key("esc")
        wait()
    else:
        key("alt", "f4")
        wait()

    # A second recording must take ownership even after pausing and
    # closing the new foreground window. The older MP3 stays paused.
    open_recording("chart.opus")
    shot("second")
    listen("second file paused", audible=False)
    key("spc")
    listen("ogg opus", audible=True)
    key("alt", "f4")
    shot("closed")
    listen("after close", audible=False)
    log = serial.read_text(errors="replace")
    if "video offloaded to AP worker" not in log or log.count("UEFI entry reached") != 1:
        raise RuntimeError("worker unavailable or guest restarted")
    print("AUDIO_PASS", "phone" if phone else "desktop", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--phone", action="store_true", help="use phone EFI and 480x1040 VirtIO portrait")
    args = parser.parse_args()
    run(args, lambda *params: check(*params, phone=args.phone), seed="seed-audio", portrait=args.phone,
        devices=("-audiodev", "wav,id=sink,path=guest.wav,out.frequency=48000,out.channels=2,out.format=s16",
                 "-device", "AC97,audiodev=sink"))
