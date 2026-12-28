#!/usr/bin/env python3
r"""Verify a single live folder in an offline, private desktop job.

Use the Debian 13 amd64 root and the pinned linker from linux-commands.md,
with libffi8, libwayland-client0, libwayland-dev, libwayland-bin and
wayland-protocols as in qemu-wayland-pair.py. Build a small command disk:

  B=$(mktemp -d)
  XML="$ROOT/usr/share/wayland-protocols/stable/xdg-shell/xdg-shell.xml"
  "$ROOT/usr/bin/wayland-scanner" client-header "$XML" "$B/xdg-shell.h"
  "$ROOT/usr/bin/wayland-scanner" private-code "$XML" "$B/xdg-shell.c"
  gcc -std=c17 -O2 -Wall -Wextra -Werror -fPIE -pie \
    -I"$ROOT/usr/include" -I"$B" -L"$ROOT/usr/lib/x86_64-linux-gnu" \
    scripts/fixtures/elf/orb-folder.c "$B/xdg-shell.c" -lwayland-client -o "$B/orb-folder"
  orbita-build import-linux "$ROOT" "$B/orb-folder" "$B/orb-folder.orbimg"
  orbita-build verify "$B/orb-folder.orbimg"
  mkfs.fat -C -F16 -s 2 -n ORBITA --invariant "$B/folder.img" 8192
  mmd -i "$B/folder.img" ::/pkg
  mcopy -i "$B/folder.img" "$B/orb-folder.orbimg" ::/pkg
  fsck.fat -n "$B/folder.img"
  mcopy -i "$B/folder.img" ::/pkg/orb-folder.orbimg - | cmp - "$B/orb-folder.orbimg"

Pass --pkg "$B/folder.img", a test-kit --efi, --verifier gui_workflow_disk
and a fresh --out directory. Use --mode close and --mode revoke separately.
Add --renderer to draw in a separate process with the only shared mapping.
No host folders or network interfaces are attached.
"""
import argparse
import json
import re
import time

from window_read import file_read
from gui_fixture import actions, arguments, gui, run, touch

PROGRAM = "orb-folder"
OPENED = "desktop: native window opened wayland pid="
EXIT = "desktop job wayland exit="
UPDATE = "linux: Wayland view updated after pointer input"
BAD = gui["GUEST_FAILURES"] + (
    "unowned frame", "linux: Wayland stopped:", "linux: Wayland launch cancelled",
    "desktop: load elf ", "[app] elf:", "linux: Telegram ", "linux: cannot bind private desktop root",
)
STATUS = {"close": 0, "revoke": 125}
COLORS = (0x2454c5, 0x7145b7, 0x10755f)
PEER_COLORS = (0x095eb2, 0x893e85, 0x076668)
DATA = (b"opened\n", b"opened\nappended\n", b"opened\nappended\nsaved\n")
SEED = b"fromshell"
OUTER = b"private"
FRESH = b"fresh"


def check(log, mode, cpus, *, renderer=False, require_stepped=False):
    """Require one actual window in the requested VM and one matching exit."""
    if (mode not in STATUS or cpus not in (1, 2, 4)
            or log.count("UEFI entry reached") != 1 or any(bad in log for bad in BAD)
            or log.count(UPDATE) != 2):
        raise ValueError("wrong mode, CPU count, boot, guest failure or missing clicks")
    at = 0

    def once(prefix, suffix=""):
        nonlocal at
        m = re.search("^" + re.escape(prefix) + suffix + r"\r?$", log, re.M)
        if log.count(prefix) != 1 or not m or m.start() < at:
            raise ValueError(f"missing, repeated or misplaced {prefix}")
        at = m.end()
        return tuple(map(int, m.groups()))

    once("Orbita OS: smp AP bring-up ", f"started_cpus={cpus} firmware_aps={cpus - 1}")
    pid, = once("desktop: load wayland pid=", r"(\d+) mapping\+image=\d+ms sdk_pages=0")
    read = file_read(log, at, log.find("linux: Wayland mapped "), required=require_stepped)
    mapped, = once("linux: Wayland mapped ",
                   rf"private root sdk=0 network=offline name={PROGRAM} elapsed_ms=(\d+)")
    once("linux: Wayland desktop decorations negotiated")
    first, = once("linux: Wayland view presented ", r"960x600 elapsed_ms=(\d+)")
    peer = "linux: Wayland peer snapshots "
    if renderer:
        once(peer + "first ", "commits=1")
    running = list(re.finditer("^" + peer + r"running commits=([1-3])\r?$", log, re.M))
    expected = 1 + int(mode == "close") + len(running) if renderer else 0
    if log.count(peer) != expected:
        raise ValueError("unexpected renderer path")
    mount, = once(OPENED, rf"{pid} mount_ms=(\d+)")
    counts = [m[1] for m in running]
    if (counts != sorted(counts) or any(m.start() < at or m.end() > log.find(EXIT)
                                         for m in running)):
        raise ValueError("misplaced or decreasing renderer counts")
    if not pid or first < mapped or log.index(UPDATE) < at:
        raise ValueError("invalid PID or first frame")
    at = log.rindex(UPDATE)
    row = dict(mode=mode, cpus=cpus, pid=pid, mapped_ms=mapped, first_ms=first, mount_ms=mount)
    if read:
        row["file_read"] = read
    if mode == "close":
        stop, calls, timers = once(
            "linux: Wayland stop ",
            r"elapsed_ms=(\d+) calls=(\d+) timers=(\d+) enosys=0 clients=1 "
            r"protocol_errors=0 frames=3 releases=3 notices=0 last=none")
        size = 960 * 600 * 4 * len(DATA)
        turns, reused = once(
            "linux: Wayland frame costs stop ",
            r"turns=(\d+) active_ms=\d+ copy_ms=\d+ commits=3 replaced=0 reused=(\d+) "
            rf"bytes={size} copied_bytes={size} partial_commits=0")
        if renderer:
            if running and running[-1].end() > log.find("linux: Wayland stop "):
                raise ValueError("renderer count after stop")
            once(peer + "stop ", "commits=3")
        if not calls or stop < first or turns < 3 or reused > 3:
            raise ValueError("inconsistent window counters")
        row.update(stop_ms=stop, calls=calls, timers=timers, turns=turns)
    elif "linux: Wayland stop " in log or "linux: Wayland frame costs stop " in log:
        raise ValueError("client report after grant revocation")
    slices, = once(EXIT, rf"{STATUS[mode]} slices=(\d+) pid={pid} ap_ticks=0 ap_calls=0")
    if slices < 4:
        raise ValueError("missing distinct scheduling slices")
    return dict(row, slices=slices, exit=STATUS[mode], renderer=renderer)


def coverage(frame, color):
    """Locate the 816 x 262 panel independently of compositor placement."""
    w, h, pixels = frame
    rgb = color.to_bytes(3, "big")
    hits = 0
    for y in range(0, h, 8):
        for x in range(0, w, 8):
            k = (y * w + x) * 3
            hits += all(abs(pixels[k + c] - rgb[c]) <= 8 for c in range(3))
    return hits * 64 / (816 * 262)


def exercise(qmp, out, root, verifier, *, mode, cpus, renderer=False, require_stepped=False):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "folder")

    def send(*codes, hold):
        if codes == (";",):
            codes = ("semicolon",)
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                 **{"hold-time": hold})

    def command(text):
        gui["type_console_text"](text, send)
        key("ret")
        gui["wait_for_gui_cycles"](serial)

    def wait(marker, count=1):
        deadline = time.monotonic() + 100
        while time.monotonic() < deadline:
            log = serial.read_text(errors="replace")
            if any(bad in log for bad in BAD) or (marker != EXIT and EXIT in log):
                break
            if log.count(marker) >= count:
                return log
            time.sleep(.2)
        raise RuntimeError(f"missing {marker} #{count} or early exit, see serial.log")

    gui["wait_ready"](serial, "software", 300)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    command("mkdir grant; echo fromshell > grant/seed; echo private > outer")
    persisted("grant/seed", SEED)
    persisted("outer", OUTER)
    suffix = " --renderer" if renderer else ""
    command(f"bg --window-home /home/user/grant {PROGRAM}{suffix}")
    wait(OPENED)
    stages = []
    colors = PEER_COLORS if renderer else COLORS
    for i, (color, expected) in enumerate(zip(colors, DATA)):
        if i:
            wait(UPDATE, i)
        # Reopen disk.img outside the VM at every boundary, before clicking.
        contents = persisted("grant/turns", expected)
        (out / f"stage-{i}.txt").write_bytes(contents)
        for _ in range(3):
            ratio = coverage(capture(f"stage-{i}"), color)
            if .75 <= ratio <= 1.2:
                break
        else:
            raise RuntimeError(f"wrong panel at stage {i}, coverage={ratio:.3f}")
        stages.append(dict(bytes=len(contents), panel_ratio=round(ratio, 4)))
        if i < 2 or mode == "close":
            touch(qmp, 960, 540)
    if mode == "revoke":
        key("ctrl", "alt", "t")
        gui["wait_for_gui_cycles"](serial, 2)
        # One shell command. The next slice sees a different inode under
        # exactly the old name, even when no intermediate lookup occurred.
        command("mv grant prior; mkdir grant; echo fresh > grant/turns")
    wait(EXIT)
    gui["wait_for_gui_cycles"](serial, 2)
    row = check(serial.read_text(errors="replace"), mode, cpus, renderer=renderer,
                require_stepped=require_stepped)
    folder = "grant" if mode == "close" else "prior"
    persisted(f"{folder}/seed", SEED)
    persisted(f"{folder}/turns", DATA[-1])
    persisted("outer", OUTER)
    if mode == "revoke":
        persisted("grant/turns", FRESH)
    capture(mode)
    row["stages"] = stages
    (out / "results.json").write_text(json.dumps(row, indent=2) + "\n")
    print("ORBITA_WAYLAND_FOLDER_PASS", row, flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.formatter_class = argparse.RawDescriptionHelpFormatter
    parser.add_argument("--mode", choices=STATUS, default="close")
    parser.add_argument("--cpus", type=int, choices=(1, 2, 4), default=1)
    parser.add_argument("--renderer", action="store_true", help="use a child process to draw")
    parser.add_argument("--require-stepped", action="store_true", help="require bounded FAT reads")
    opts = parser.parse_args()
    run(opts, lambda *args: exercise(*args, mode=opts.mode, cpus=opts.cpus, renderer=opts.renderer,
                                     require_stepped=opts.require_stepped),
        cpus=opts.cpus, memory_mib=1536)
