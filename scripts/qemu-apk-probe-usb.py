#!/usr/bin/env python3
"""Exercise one explicit APK registration on an isolated x86-64 USB test boot.

Use the guest's graphical terminal. The only block device is a new, protected
USB image. There is no AHCI home disk, network, autorun or translated APK.
"""
import json
from pathlib import Path
import re
import runpy
import time

import check_android_native
import desktop_usb
import gui_fixture


def sibling(name):
    return runpy.run_path(str(Path(__file__).with_name(name)))


APK = sibling("qemu-apk-prologue.py")
BUILDER = sibling("make-apk-probe-usb.py")
MEDIA = sibling("qemu-desktop-file.py")
PROJECTION = BUILDER["MARKER"].decode("ascii")
PREFIX = "apk-usb: command "
TIMING = re.compile(re.escape(PREFIX) + r"status=([0-3]) elapsed_ns=([0-9]{1,20})")
OPEN = "--open " + APK["PACKAGE"]
STEPS = (
    ("absent", OPEN, 1), ("register", "--install-usb", 0),
    ("first", OPEN, 3), ("second", OPEN, 3),
    ("remove", "--remove " + APK["PACKAGE"], 0), ("denied", OPEN, 1),
)
BAD = (*MEDIA["STOP"], "apk-usb: refused", "ARM64 APK ", "android offloaded to AP worker",
       "desktop: native window opened", "native: Linux", "disk error", "flushed=false")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def check_boot(text):
    desktop_usb.require_protected(text)
    require(text.count("UEFI entry reached") == 1 and text.count(PROJECTION) == 1
            and text.index("usb: protected BOT ") < text.index(PROJECTION)
            < text.index("desktop-volume: programs=")
            and not any(mark in text for mark in BAD), "not a clean APK USB boot")


def check_rows(text):
    """Require the two actual ring-3 entries and the exact Application traces."""
    check_boot(text)
    reports = [[], [], [], [], [], []]
    timings, events = [], []
    ready = False
    for line in text.splitlines():
        if PROJECTION in line:
            ready = True
        prefixes = [s for s in (APK["MARKER"], "APK registration ", check_android_native.PREFIX,
                                PREFIX) if s in line]
        if not prefixes:
            continue
        index = len(timings)
        require(ready and index < len(STEPS) and len(prefixes) == 1, "unexpected USB record")
        prefix = prefixes[0]
        row = line[line.index(prefix):].rstrip()
        if prefix == PREFIX:
            match = TIMING.fullmatch(row)
            require(match and int(match[1]) == STEPS[index][2] and int(match[2]) < 2**64,
                    "wrong status or timing")
            timings.append(int(match[2]))
        elif prefix == check_android_native.PREFIX:
            match = check_android_native.ENTRY.fullmatch(row)
            require(index in (2, 3) and not reports[index] and match and 0 < int(match[1]) < 2**32
                    and tuple(map(int, match.groups()[1:4])) == APK["totals"](False, True),
                    "unexpected native event")
            events.append(dict(step=index, pid=int(match[1]), elapsed_ms=int(match[5])))
            reports[index].append("ring3")
        else:
            reports[index].append(row)
    opened = ["ring3", APK["OPENED"], *(APK["MARKER"] + s for s in APK["expected"](False, True))]
    require(len(timings) == 6 and reports == [[APK["REFUSED"]], [APK["ADDED"]], opened, opened,
                                             [APK["REMOVED"]], [APK["REFUSED"]]],
            "wrong registration, owner, certificate, method, exception or removal trace")
    return timings, events


def summarize(text, samples):
    """Compare guest command time and independent device counters, never launcher UI latency."""
    timings, events = check_rows(text)
    require(len(samples) == 7 and all(len(s) == 2 and all(type(n) is int and n >= 0 for n in s)
                                     for s in samples), "missing device samples")
    rows = []
    for i, (name, _, status) in enumerate(STEPS):
        size, calls = (end - begin for end, begin in zip(samples[i + 1], samples[i], strict=True))
        require(size >= 0 and size % 512 == 0 and 0 <= calls <= size // 512
                and (size == 0) == (calls == 0), "bad USB read accounting")
        if i == 1:
            require(size >= APK["APK"][1], "missing mandatory cold verification")
        elif i in (2, 3):
            require(0 < size <= 3 * 65536, "missing bounded authenticated reads")
        else:
            require(size == 0, "USB data read by a control or removal")
        rows.append(dict(command=name, status=status, elapsed_ns=timings[i],
                         device_read_bytes=size, device_read_operations=calls))
    return dict(architecture="x86_64", package=APK["PACKAGE"], version=49279, dex=6,
                file_sha256=APK["APK"][2], certificate_sha256=APK["CERT"],
                commands=rows, native_events=events, device_write_bytes=0,
                activity_started=False, stop=APK["FAILURE"])


def wait(serial, step):
    until = time.monotonic() + (1200 if step == 2 else 120)
    while time.monotonic() < until:
        text = serial.read_text(errors="replace")
        if text.endswith("\n") and text.count(PREFIX) >= step:
            return
        if any(mark in text for mark in BAD):
            raise RuntimeError("guest fault during USB test")
        time.sleep(.2)
    raise TimeoutError(f"no complete USB command {step}")


def exercise(qmp, out, root, verifier):
    serial = root / "serial.log"
    key, command, capture, _ = gui_fixture.actions(qmp, out, root, verifier, "usb")
    gui_fixture.gui["wait_ready"](serial, "software", 180)
    key("ctrl", "alt", "t")
    capture("terminal")
    before = serial.read_text(errors="replace")
    check_boot(before)
    require(all(tag not in before for tag in (PREFIX, "APK registration ", APK["MARKER"],
                                              check_android_native.PREFIX)), "early entry")
    samples = [MEDIA["media_stats"](qmp, operations=True)]
    for i, (name, arg, _) in enumerate(STEPS, 1):
        command("apk-prologue " + arg)
        wait(serial, i)
        capture(name)
        samples.append(MEDIA["media_stats"](qmp, operations=True))
    text = serial.read_text(errors="replace")
    require(text.startswith(before), "guest reset or replaced serial log")
    return summarize(text, samples)


def launch(args):
    loaded = {}

    def medium(image):
        require(not loaded, "one USB boot per sample")
        loaded.update(BUILDER["build"](image, args.efi, args.apk, args.program, args.system))

    def run(qmp, out, root, verifier):
        result = exercise(qmp, out, root, verifier)
        result.update(files=loaded["files"], image_sha256=loaded["sha256"],
                      cpu_accelerator=args.cpu_accelerator)
        (out / "registration.json").write_text(json.dumps(result, indent=2) + "\n")
        print("X86_APK_USB_REGISTRATION_PASS", result["commands"], flush=True)

    args.pkg = medium
    gui_fixture.run(args, run, network=False, cpus=1, memory_mib=3072, usb_boot=True)


def main():
    parser = gui_fixture.arguments(__doc__)
    parser.set_defaults(pkg=None)
    parser.add_argument("--apk", type=Path, required=True)
    parser.add_argument("--program", type=Path, required=True)
    parser.add_argument("--system", type=Path)
    args = parser.parse_args()
    if args.pkg is not None:
        parser.error("the protected image is built in a new private directory")
    launch(args)


if __name__ == "__main__":
    main()
