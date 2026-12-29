#!/usr/bin/env python3
"""Cold, offline desktop launch of the unchanged x86-64 Telegram executable.

Use the official Telegram 7.5.4 Linux executable and a separate system volume
from build-source-desktop.py. The temporary program disk has no Telegram bundle,
updater, prepared process, launcher shortcut, or desktop settings.
"""
from pathlib import Path
import hashlib
import json
import re
import subprocess
import time

import elf_telegram as tg
from gui_fixture import actions, arguments, gui, run

PROGRAM = (279234536, "739bd108eee6ade6274f9baa72047ed0c82db78a5313c29f3313adca3b2718e2")
LOCK = Path(__file__).resolve().parents[1] / "crates/orbita-linux-abi/profiles/source-desktop.lock"
SIZE, DIGEST = LOCK.read_text("ascii").split()
SYSTEM = (int(SIZE), DIGEST)
MAIN = "/programs/Telegram"
LIBRARIES = "/system/desktop.tar"
STOP = ("PANIC:", "Exception Type", "desktop job wayland exit=", "desktop: load telegram",
        "linux: Telegram mapped", "source-window: rejected", "desktop-volume: unavailable")


def contents(stream):
    digest = hashlib.sha256()
    size = 0
    while part := stream.read(1024 * 1024):
        digest.update(part)
        size += len(part)
    return size, digest.hexdigest()


def validate(path, pin):
    if not path.is_file() or path.is_symlink() or path.stat().st_size != pin[0]:
        raise ValueError(f"wrong input type or length for {path.name}")
    with path.open("rb") as source:
        if contents(source) != pin:
            raise ValueError(f"unexpected {path.name} digest")


def check_media(image):
    for name, pin in ((MAIN, PROGRAM), (LIBRARIES, SYSTEM)):
        with subprocess.Popen(["mcopy", "-i", image, "::" + name, "-"], stdout=subprocess.PIPE) as copy:
            result = contents(copy.stdout)
            if copy.wait(timeout=20) or result != pin:
                raise ValueError(f"unexpected bytes on the program medium at {name}")


def medium(image, program, system):
    """Copy bytes verbatim to a disposable data disk. No guest application is run here."""
    validate(program, PROGRAM)
    validate(system, SYSTEM)
    if image.exists() or image.is_symlink():
        raise ValueError("need a fresh medium")
    subprocess.run(["mkfs.fat", "-C", "-F", "16", "-s", "16", "-n", "ORBITA",
                    image, str(336 * 1024)], check=True, timeout=30)
    subprocess.run(["mmd", "-i", image, "::/pkg", "::/programs", "::/system"], check=True, timeout=30)
    for source, target in ((program, MAIN), (system, LIBRARIES)):
        subprocess.run(["mcopy", "-i", image, source.resolve(), "::" + target], check=True, timeout=80)
    check_media(image)
    print("verified raw desktop and libraries", PROGRAM[0], SYSTEM[0], flush=True)


def session_start(before):
    if (before.count("UEFI entry reached") != 1
            or before.count("desktop-volume: programs=1 deferred=true") != 1
            or any(tag in before for tag in (*STOP, "desktop-reader:", "desktop-source:",
                                             "packages: read on demand ", "packages: acquisition ", "native: ", "shell-clock:",
                                             "desktop: load wayland ", "linux: Wayland content "))):
        raise ValueError("a program already ran or the medium was not mounted cold")


def summarize(log, changed):
    """Require a reader, a checked system and one interactive unregistered window."""
    if (not 0.04 < changed <= 1 or log.count("UEFI entry reached") != 1
            or any(tag in log for tag in STOP)):
        raise ValueError("failed offline transition")
    def one(prefix, pattern):
        lines = [line for line in log.splitlines() if line.startswith(prefix)]
        match = re.fullmatch(pattern, lines[0]) if len(lines) == 1 and log.count(prefix) == 1 else None
        if not match:
            raise ValueError(f"expected one record for {prefix}")
        return tuple(map(int, match.groups()))
    began, stopped = one("desktop-reader:", rf"desktop-reader: pid=1 status=0 bytes={PROGRAM[0]} "
                         r"metadata=4041 begin_us=(\d+) stopped_us=(\d+)")
    checked, loaded, ready = one("desktop-source: reader=", "desktop-source: reader=1 prefix=736 regions=3 "
                                 rf"imports=32767 system_bytes={SYSTEM[0]} checked_us=(\d+) "
                                 r"loaded_us=(\d+) ready_us=(\d+)")
    queued, = one("desktop-source: queued", r"desktop-source: queued pid=2 time_us=(\d+)")
    mount, = one("desktop: native window opened wayland ", r"desktop: native window opened wayland pid=2 mount_ms=(\d+)")
    def acquisition(size):
        marker = f"packages: acquisition bytes={size} "
        read, finish, start = one(marker, marker + r"cluster=\d+ read_us=(\d+) finish_us=(\d+) begin_us=(\d+)")
        return start, start + read + finish, read, finish
    start, done, read_us, finish_us = acquisition(PROGRAM[0])
    system, end, _, _ = acquisition(SYSTEM[0])
    one("native: Linux ", r"native: Linux ring3 pid=1 calls=\d+ exit=0 load_ms=\d+ run_ms=\d+ peak_threads=1 unknown=0")
    one("desktop: load wayland ", r"desktop: load wayland pid=2 mapping\+image=\d+ms sdk_pages=0")
    one("linux: Wayland mapped ", r"linux: Wayland mapped private root sdk=0 network=offline name=Telegram elapsed_ms=\d+")
    frame, = one("source-window: frame_us=", r"source-window: frame_us=(\d+)")
    calls, frames = one("linux: Wayland first ",
                        r"linux: Wayland first elapsed_ms=\d+ calls=(\d+) timers=\d+ enosys=0 clients=\d+ "
                        r"protocol_errors=0 frames=(\d+) releases=\d+ notices=\d+ last=none")
    order = [f"packages: acquisition bytes={PROGRAM[0]} ", "native: Linux ", "desktop-reader:",
             f"packages: acquisition bytes={SYSTEM[0]} ", "desktop-source: reader=", "desktop: load wayland ",
             "desktop-source: queued", "linux: Wayland mapped ", "linux: Wayland content ",
             "source-window: frame_us=", "linux: Wayland view presented ", "linux: Wayland first ",
             "desktop: native window opened wayland ", "linux: Wayland view updated after pointer input"]
    places = [log.find(marker) for marker in order]
    stages = [start, done, began, stopped, checked, system, end, loaded, ready, queued, frame]
    if (not start or not calls or not frames or not read_us or frame <= queued or stages != sorted(stages)
            or -1 in places or places != sorted(places) or log.count("packages: acquisition ") != 2):
        raise ValueError("source window did not reach a verified interactive frame")
    return dict(source_bytes=PROGRAM[0], sha256=PROGRAM[1], system_bytes=SYSTEM[0],
                source_read_us=read_us, source_finish_us=finish_us, acquisition_to_frame_us=frame-start,
                acquisition_to_queue_us=queued-start, queue_to_frame_us=frame-queued,
                reader_us=stopped-began, admitted_us=checked-stopped,
                system_read_us=loaded-checked, system_check_us=ready-loaded, mount_ms=mount,
                first_calls=calls, first_frames=frames, changed=round(changed, 5), clicks=1, pid=2)


def exercise(qmp, out, root, verifier):
    serial = root / "serial.log"
    key, command, capture, _ = actions(qmp, out, root, verifier, "desktop")
    gui["wait_ready"](serial, "software", 180)
    key("ctrl", "alt", "t")
    capture("terminal")
    before = serial.read_text(errors="replace")
    session_start(before)
    launch = time.monotonic()
    print("requesting first command", MAIN, flush=True)
    command("bg --window " + MAIN)

    def current():
        text = serial.read_text(errors="replace")
        if not text.startswith(before) or any(tag in text for tag in STOP):
            raise RuntimeError("desktop program stopped, see private serial log")
        return text

    pending = ["packages: read on demand ", "desktop-reader:", "desktop-source: reader=",
               "desktop-source: queued", "linux: Wayland first ", "desktop: native window opened wayland "]
    while time.monotonic() - launch < 1050:
        text = current()
        while pending and pending[0] in text:
            print("observed", pending.pop(0).strip(), flush=True)
        if "desktop: native window opened wayland " in text:
            break
        time.sleep(.3)
    else:
        raise TimeoutError("no first frame")
    deadline = time.monotonic() + 200
    previous = None
    while time.monotonic() < deadline:
        current()
        frame = capture("first" if previous is None else "welcome")
        button = tg.welcome_button(frame)
        if button is not None and button == previous:
            break
        previous = button
    else:
        raise TimeoutError("no stable Telegram welcome button")
    if "view updated after pointer input" in current():
        raise RuntimeError("unexpected input before welcome click")
    tg.welcome_input(qmp, *button[:2], quick=False)
    deadline = time.monotonic() + 200
    while time.monotonic() < deadline:
        current()
        after = capture("after-click")
        changed = tg.transition(frame, after, button)
        if (changed > .04 and tg.past_header(after, button)
                and "view updated after pointer input" in current()):
            break
    else:
        raise TimeoutError("no change after a single click")
    result = summarize(current(), changed)
    check_media(root / "packages.img")
    (out / "results.json").write_text(json.dumps(result, indent=2) + "\n")
    print("ORBITA_DIRECT_DESKTOP_PASS", json.dumps(result), flush=True)


def main():
    parser = arguments(__doc__)
    parser.add_argument("--program", required=True, type=Path)
    parser.add_argument("--system", required=True, type=Path)
    args = parser.parse_args()
    args.pkg = lambda image: medium(image, args.program, args.system)
    run(args, exercise, network=False, cpus=1, memory_mib=3072)


if __name__ == "__main__":
    main()
