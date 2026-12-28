#!/usr/bin/env python3
r"""Exercise actual x86-64 pthreads on a private, offline Orbita Wayland display.

Build once on Debian 13 amd64 with ld-orbita.so prepared as in linux-commands.md.
ROOT contains libc6, libffi8, libwayland-client0, libwayland-dev, libwayland-bin
and wayland-protocols. The scanner and compiler are build tools only.

  B=$(mktemp -d)
  mkdir "$B/commands"
  XML="$ROOT/usr/share/wayland-protocols/stable/xdg-shell/xdg-shell.xml"
  "$ROOT/usr/bin/wayland-scanner" client-header "$XML" "$B/xdg-shell.h"
  "$ROOT/usr/bin/wayland-scanner" private-code "$XML" "$B/xdg-shell.c"
  gcc -std=c17 -O2 -Wall -Wextra -Werror -fPIE -pie -pthread \
    -I"$ROOT/usr/include" -I"$B" -L"$ROOT/usr/lib/x86_64-linux-gnu" \
    scripts/fixtures/elf/orb-pair.c "$B/xdg-shell.c" -lwayland-client -o "$B/orb-pair"
  orbita-build import-linux "$ROOT" "$B/orb-pair" "$B/commands/orb-pair.orbimg"
  orbita-build verify "$B/commands/orb-pair.orbimg"
  orbita-build pack-all --commands "$B/commands"

Use --pkg target/orbita-commands-pkg.img with the same binary for --mode serial
and --mode pair. Select --cpus 1, 2 or 4, --efi, --out and optionally
--cpu-accelerator kvm. Each run uses a new, disconnected VM and disk.
"""
import argparse
import json
from pathlib import Path
import re
import runpy
import time

from gui_fixture import actions, arguments, gui, run, touch

PROGRAM = "orb-pair"
window = runpy.run_path(str(Path(__file__).with_name("qemu-wayland-window.py")))
window["SIZES"][PROGRAM] = (960, 600)
BAD = window["BAD"] + gui["GUEST_FAILURES"] + ("linux: Wayland launch cancelled",)
START = "desktop: load wayland pid="
EXIT = "desktop job wayland exit="
UPDATE = "linux: Wayland view updated after pointer input"
PAIR = "linux: desktop pair "
FIELDS = ("attempts", "completed", "overlap", "peer_syscalls", "peer_timers", "failures")
COUNTERS = re.compile("^" + PAIR + " ".join(name + r"=(\d+)" for name in FIELDS) + r"\r?$", re.M)
COLORS = {"serial": (0x2463df, 0xe39526, 0xac4ed8), "pair": (0x2463df, 0x21bc6d, 0x14bed5)}


def check(log, count, mode, cpus):
    """Require one clean stop report per process, even in the control run."""
    hardware = re.findall(r"^Orbita OS: smp AP bring-up started_cpus=(\d+) firmware_aps=(\d+)\r?$",
                          log, re.M)
    if (mode not in COLORS or cpus not in (1, 2, 4) or (mode == "pair" and cpus == 1)
            or hardware != [(str(cpus), str(cpus - 1))] or any(bad in log for bad in BAD)):
        raise ValueError("unexpected CPU configuration or guest failure")
    rows = window["check"](log, count, PROGRAM)
    if log.count(PAIR) != count or log.count(START) != count:
        raise ValueError("wrong number of desktop pair reports or launches")
    for row, block in zip(rows, log.split(START)[1:]):
        job, _, _ = block.partition(EXIT)
        matches = COUNTERS.findall(job)
        if (len(matches) != 1 or row["frames"] != 3 or row["clients"] != 1
                or row["releases"] != 3 or job.count(UPDATE) != 2
                or job.index(PAIR) < job.rindex(UPDATE)):
            raise ValueError("missing pair counters, clicks or frames for this window")
        pair = dict(zip(FIELDS, map(int, matches[0])))
        n = pair["completed"]
        calls, ticks = pair["peer_syscalls"], pair["peer_timers"]
        if mode == "serial":
            if any(pair.values()):
                raise ValueError(f"unexpected pair work in control: {pair}")
        elif (pair["failures"] or not 0 < pair["overlap"] <= n <= pair["attempts"]
              or calls + ticks != n or not 0 < calls <= row["calls"] or not 0 < ticks <= row["timers"]):
            raise ValueError(f"missing overlap or inconsistent pair counters: {pair}")
        row.update(pair=pair, mode=mode, cpus=cpus)
    return rows


def coverage(frame, color):
    """Measure the solid interior around the click, allowing for the cursor."""
    w, h, pixels = frame
    rgb = color.to_bytes(3, "big")
    hits = 0
    for y in range(h // 2 - 80, h // 2 + 80, 8):
        for x in range(w // 2 - 120, w // 2 + 120, 8):
            index = 3 * (y * w + x)
            hits += all(abs(pixels[index + channel] - rgb[channel]) <= 8 for channel in range(3))
    return hits / 600


def exercise(qmp, out, root, verifier, *, repeat, mode, cpus):
    serial = root / "serial.log"
    key, _, capture, _ = actions(qmp, out, root, verifier, "pair")

    def send(*codes, hold):
        qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                 **{"hold-time": hold})

    def wait(marker, count, expected_exits):
        deadline = time.monotonic() + 120
        while time.monotonic() < deadline:
            log = serial.read_text(errors="replace")
            if any(bad in log for bad in BAD) or log.count(EXIT) > expected_exits:
                break
            if log.count(marker) >= count:
                return log
            time.sleep(.2)
        raise RuntimeError(f"missing {marker} #{count}, see serial.log")

    gui["wait_ready"](serial, "software", 300)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial)
    measurements = []
    for i in range(1, repeat + 1):
        gui["type_console_text"](f"bg --window {PROGRAM}", send)
        key("ret")
        wait("desktop: native window opened wayland pid=", i, i - 1)
        fractions = []
        for stage, color in enumerate(COLORS[mode]):
            if stage:
                wait(UPDATE, 2 * (i - 1) + stage, i - 1)
            for _ in range(3):
                ratio = coverage(capture(f"{i}-{stage}"), color)
                if ratio >= .9:
                    break
            else:
                raise RuntimeError(f"unexpected {mode} frame at stage {stage}, coverage={ratio:.3f}")
            fractions.append(round(ratio, 4))
            touch(qmp, 960, 540)
        measurements.append(fractions)
        wait(EXIT, i, i)
        gui["wait_for_gui_cycles"](serial)
        rows = check(serial.read_text(errors="replace"), i, mode, cpus)
        for row, fractions in zip(rows, measurements):
            row["coverage"] = fractions
        (out / "results.json").write_text(json.dumps(rows, indent=2) + "\n")
        print(rows[-1], flush=True)
    print("ORBITA_WAYLAND_PAIR_PASS", mode, cpus, repeat, flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.formatter_class = argparse.RawDescriptionHelpFormatter
    parser.add_argument("--mode", choices=COLORS, required=True)
    parser.add_argument("--cpus", choices=(1, 2, 4), type=int, default=2)
    parser.add_argument("--repeat", choices=range(1, 5), type=int, default=2)
    opts = parser.parse_args()
    if opts.mode == "pair" and opts.cpus == 1:
        parser.error("a pair requires at least two vCPUs")
    run(opts, lambda *args: exercise(*args, repeat=opts.repeat, mode=opts.mode, cpus=opts.cpus),
        cpus=opts.cpus, memory_mib=1536)
