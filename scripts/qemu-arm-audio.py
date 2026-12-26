#!/usr/bin/env python3
"""Validate ARM64 VirtIO Sound using the existing non-musical recording fixtures.

The private guest emits PCM only to a temporary QEMU WAV sink. Data and the
seeded disk are discarded together. The test does not open a host speaker.
"""
import argparse
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
import time

from gui_fixture import actions

HERE = Path(__file__).resolve().parent
phone = runpy.run_path(str(HERE / "qemu-arm-phone.py"))
audio = runpy.run_path(str(HERE / "qemu-audio.py"))
mobile = phone["mobile"]


def bright(frame, x, y):
    i = 3 * (480 * y + x)
    return min(frame[i:i + 3]) > 205


def prompt(frame):
    # The cursor keeps blinking even on an idle console. Wait for the
    # coloured user@node prompt, never for identical whole-screen frames.
    # The stock starter buttons add 51–52 pixels above a fresh prompt.
    # Require each label independently before changing the sampled row.
    # Never pool green pixels from two rows or accept a settings switch.
    shortcuts = all(mobile["contrast"](frame, (x, 106, x + 138, 139), 60) >= 160
                    for x in (14, 172, 330))
    if shortcuts and not mobile["terminal_content"](frame):
        return False
    top = 196 if shortcuts else 145
    ink = 0
    for y in range(top, top + 29):
        for x in range(8, 116):
            offset = 3 * (480 * y + x)
            red, green, blue = frame[offset:offset + 3]
            ink += green > 155 and green - red > 44 and green - blue > 23
    return ink >= 70


# The stock portrait deck has two short rails from y=369 to y=579.
# ARM starts at 62% volume. Sample on either side of its y=449 fill edge
# without touching the percentage, rounded ends or speaker glyph.
VOLUME_EMPTY = (385, 426, 431, 442)
# A narrow side strip misses the digits centred on y=403.
ABOVE_80 = (378, 402, 384, 406)
BELOW_80 = (378, 415, 384, 420)
VOLUME_FILL = (385, 462, 431, 480)
VOLUME_BASE = (385, 495, 431, 512)


def panel(frame):
    intensity = mobile["intensity"]
    return (all(intensity(frame, a) > 205 for a in (
        mobile["LEVEL_TOP"], mobile["LEVEL_BASE"], VOLUME_FILL, VOLUME_BASE))
        and intensity(frame, mobile["PANEL_BACKDROP"]) < 130)


def initial_level(frame):
    return panel(frame) and mobile["intensity"](frame, VOLUME_EMPTY) < 105


def raised_level(frame, before):
    return (panel(frame) and mobile["intensity"](frame, ABOVE_80) < 105
            and mobile["intensity"](frame, BELOW_80) > 205
            and mobile["intensity"](frame, VOLUME_EMPTY) > 205
            and mobile["fraction"](frame, before, VOLUME_EMPTY, 30) > .90)


def playing(frame):
    # Detect both pause bars as well as the gap. A missing transport also
    # has an empty centre and must not pass this test.
    return initial_level(frame) and all(
        bright(frame, 292, y) and not bright(frame, 298, y) and bright(frame, 304, y)
        for y in (182, 186, 190))


def paused(frame):
    # The gap between the two bars becomes the center of the play triangle.
    return initial_level(frame) and all(bright(frame, 298, y) for y in (184, 186, 188))


def exercise(args, root):
    devices = (
        "-audiodev", "wav,id=sink,path=guest.wav,in.voices=0,out.voices=1,out.frequency=48000,out.channels=2,out.format=s16",
        "-device", "virtio-sound-device,streams=1,audiodev=sink",
    )
    subprocess.run([str(args.verifier.resolve(strict=True)), "seed-audio", str(root / "phone.img")],
                   timeout=20, check=True)
    with phone["boot"](args, root, "audio", devices=devices) as p:
        p.wait_for("ARM64 VirtIO Sound PCM 48000 Hz stereo")
        p.wait_for("ARM64 VirtIO Sound acknowledged")
        p.settle()
        key, command, _, _ = actions(p.qmp, p.out, root, None, "audio")
        wav = root / "guest.wav"

        def check_guest():
            state = p.log.read_text(errors="replace")
            markers = ["ARM64 fault", "ARM64 panic", "VirtIO Sound disabled", "incomplete"]
            if p.proc.poll() is not None or any(s in state for s in markers):
                raise RuntimeError(f"the guest stopped delivering PCM\n{state[-2048:]}")

        def listen(name, audible=True):
            # Allow the old queue to drain. Test the device output, not
            # just the position reported by the application timer.
            time.sleep(.70)
            start = wav.stat().st_size
            # A contended single-core TCG guest may deliver fewer periods
            # per wall second. Preserve the required amount of actual PCM.
            deadline = time.monotonic() + (60 if audible else 2.5)
            count = 0
            while time.monotonic() < deadline:
                time.sleep(.32)
                check_guest()
                count = audio["audio_windows"](wav, start)
                if audible and count >= 12:
                    break
                if not audible and count:
                    raise RuntimeError(f"stale audio after {name} ({count} PCM windows)")
            if audible and count < 12:
                p.frame("no-pcm")
                raise RuntimeError(f"insufficient audio at {name} ({count} PCM windows)")
            emitted = (wav.stat().st_size - start) // 3840
            print(f"verified {name}, {count} matching windows, {emitted} PCM periods", flush=True)

        mobile["developer_page"](p, enable=True, prefix="sound-")
        key("ctrl", "alt", "t")
        p.frame("console", prompt)
        command("open video /home/user/" + ("chart.mp3" if args.cover else "spiral.flac"))
        time.sleep(1.1)
        key("end")
        time.sleep(.55)
        key("home")
        time.sleep(.55)
        key("l")
        time.sleep(.55)
        p.frame("paused")
        listen("initial pause", False)
        key("spc")
        listen("player")
        running = p.frame("playing")
        if args.cover:
            audio["verify_cover"](running, "player", 53, 140, 374)
        p.swipe(236, 1035, 237, 650)
        p.settle()
        p.frame("background")
        listen("home")
        p.swipe(428, 18, 418, 730)
        p.wait_for("ARM64 panel visible=true")
        p.settle()
        on = p.frame("control-center", playing)
        p.settle()
        if args.cover:
            audio["verify_cover"](on, "control center", 371, 159, 64)
        p.tap(298, 187)
        p.settle()
        off = p.frame("center-paused", paused)
        if mobile["fraction"](on, off, (260, 150, 336, 230), 30) < .008:
            raise RuntimeError("play/pause action did not change the transport")
        listen("control center pause", False)
        p.tap(298, 187)
        p.frame("center-resumed", playing)
        listen("control center resume")
        check_guest()

    if args.disconnected:
        # A second boot must discover the changed device list and keep
        # the saved level control, with no invented AC'97 or PIT sink.
        with phone["boot"](args, root, "disconnected") as p:
            p.wait_for("ARM64 no PCM output")
            p.settle()
            p.swipe(428, 18, 418, 730)
            p.wait_for("ARM64 panel visible=true")
            p.settle()
            before = p.frame("no-device", initial_level)
            p.settle()
            p.tap(408, 411)  # 80% of the compact sound rail
            p.settle()
            p.frame("saved-level", lambda f: raised_level(f, before))
            if "VirtIO Sound acknowledged" in p.log.read_text(errors="replace"):
                raise RuntimeError("the guest reported a nonexistent audio device")
    print("ARM64_AUDIO_PASS", "MP3" if args.cover else "FLAC", flush=True)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--qemu", default=os.environ.get("QEMU_ARM_BIN", "qemu-system-aarch64"))
    cli.add_argument("--image", default=Path("target/orbita-phone-arm64.Image"), type=Path)
    cli.add_argument("--verifier", default=Path("target/debug/examples/gui_workflow_disk"), type=Path)
    cli.add_argument("--out", type=Path, default=Path("target/qemu-arm-audio"))
    cli.add_argument("--ram", type=int, choices=(384, 512, 768, 1024), default=768)
    cli.add_argument("--cover", action="store_true", help="check tagged MP3 instead of FLAC")
    cli.add_argument("--disconnected", action="store_true", help="reboot with no audio device")
    with tempfile.TemporaryDirectory(prefix="orbita-arm-audio-") as tmp:
        exercise(cli.parse_args(), Path(tmp))
