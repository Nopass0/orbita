#!/usr/bin/env python3
"""Check process volume on a fresh offline test-kit desktop with a null AC97 sink."""
import re
import time

from gui_fixture import actions, arguments, gui, run


def exercise(qmp, out, root, verifier):
    serial = root / "serial.log"
    key, command, capture, _ = actions(qmp, out, root, verifier, "mixer")
    gui["wait_ready"](serial, "software", 240)

    def log():
        text = serial.read_text(errors="replace")
        if any(m in text for m in gui["GUEST_FAILURES"]) or "exit=139" in text:
            raise RuntimeError("guest stopped during the mixer test")
        return text

    def wait(pattern, start):
        end = time.monotonic() + 90
        while time.monotonic() < end:
            if match := re.search(pattern, log()[start:]):
                return match
            time.sleep(.25)
        raise TimeoutError(f"missing {pattern!r}, expected a test-kit desktop and video package")

    if "audio output = AC97 PCM 48000 Hz stereo" not in log():
        raise RuntimeError("AC97 not available")
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial)
    command("mixer master 100")
    command("mixer video 80")
    start = len(log())
    command("bg video")
    pid = int(wait(r"desktop: native window opened video pid=(\d+)\b", start)[1])

    def level(value, since):
        # Only the actual callback of a non-empty driver queue reports gain.
        wait(rf"ac97 client pid={pid} gain={value}\b", since)
        print(f"pid={pid} gain={value}/1000000", flush=True)

    def set_level(channel, setting, expected):
        since = len(log())
        command(f"mixer {channel} {setting}")
        level(expected, since)

    level(800_000, start)
    capture("video")
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial)
    client = f"pid{pid}"
    set_level(client, "35", 280_000)
    set_level(client, "mute", 0)
    command(f"mixer {client} 44")
    set_level(client, "unmute", 352_000)
    set_level("master", "50", 176_000)
    set_level("video", "mute", 0)
    set_level("video", "unmute", 176_000)
    set_level(client, "reset", 400_000)
    set_level(client, "60", 240_000)
    command("mixer apps")
    capture("levels")
    command("open settings sound")
    capture("settings")
    if log().count("UEFI entry reached") != 1:
        raise RuntimeError("unexpected guest restart")


if __name__ == "__main__":
    run(arguments(__doc__).parse_args(), exercise, desktop_mode=(1920, 1080, 768), devices=(
        "-audiodev", "none,id=sink", "-device", "AC97,audiodev=sink",
    ))
