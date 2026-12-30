#!/usr/bin/env python3
"""Open Debian weston-simple-shm or Telegram through Files on a release USB boot.

No terminal, test-kit, secondary disk or network. Either use the original
filename or supply the same bytes under the short name shm.
"""
from hashlib import sha256
import json
import mmap
from pathlib import Path, PurePosixPath
import re
import runpy
import time

import desktop_opening
import desktop_usb
import desktop_usb_fat as fat
import desktop_usb_profile as profile
import desktop_usb_reader as reader
import frame_timing
from gui_fixture import actions, arguments, changed, run

USB = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-usb.py")))
BUILD, DISK = USB["BUILD"], USB["CLIENT"]
PROGRAM, NAME = USB["FILES"]["CLIENT"], USB["FILES"]["NAME"]
EXIT = "desktop job wayland exit="
NAMES = (NAME, "shm")
WHITE = re.compile(rb"[\xf0-\xff]{2700,}")


def window(frame):
    """Find Weston's 960x600 buffer by its white rim and concentric moving rings."""
    w, h, rgb = frame
    if (w, h) != (1920, 1080) or len(rgb) != w * h * 3:
        raise ValueError("expected the standard 1080p release desktop")

    def pixel(x, y):
        i = 3 * (y * w + x)
        return rgb[i:i+3]

    def distance(a, b):
        return sum(abs(x - y) for x, y in zip(a, b))

    # The top 20 rows are white. The window may be offset by another
    # open app. Refine the centre against the pixels on four equal radii.
    for y in range(50, h - 580, 9):
        band = WHITE.search(rgb[3*w*y:3*w*(y+1)])
        if band is None:
            continue
        middle = round((band.start() + band.end()) / 6)
        candidates = []
        for cx in (middle, middle - 1, middle + 1):
            if not 480 <= cx <= w-480:
                continue
            for cy in range(y + 280, min(y + 302, h - 299)):
                if any(min(pixel(cx + dx, cy + dy)) < 230
                       for dx, dy in ((-470, 0), (470, 0), (0, 290), (0, -290))):
                    continue
                radii = range(8, 200, 4)
                rings = [pixel(cx + r, cy) for r in radii]
                if sum(distance(a, b) > 80 for a, b in zip(rings, rings[1:])) < 20:
                    continue
                error = [max(distance(a, pixel(cx + dx, cy + dy))
                             for dx, dy in ((-r, 0), (0, r), (0, -r))) for a, r in zip(rings, radii)]
                if sum(d <= 85 for d in error) >= 36:
                    candidates.append((sum(error), (cx, cy)))
        if candidates:
            return min(candidates)[1]
    return None


def restored(selected, closed, center):
    """Require the same Files pixels under the animated disk, even during fade-out."""
    if window(closed) is not None:
        return False
    w, h, rgb = closed
    cx, cy = center
    if (selected[:2] != (w, h) or len(selected[2]) != len(rgb)
            or not 480 <= cx <= w-480 or not 300 <= cy <= h-300):
        raise ValueError("invalid Files reference or Weston coordinates")
    # At this fixed position the underlying Files pane does not contain
    # the pointer, text caret, clock or Run hover. No color tolerance: a
    # translucent client can be just one channel value off the original.
    for y in range(cy - 160, cy + 160):
        i = (y * w + cx - 160) * 3
        if selected[2][i:i+960] != rgb[i:i+960]:
            return False
    # A fading solid fill could already match the middle. Check both
    # vertical edges of the former rim outside Files, away from controls.
    for x in (cx - 470, cx + 470):
        for y in range(cy - 64, cy + 64, 8):
            i = (y * w + x) * 3
            if selected[2][i:i+3] != rgb[i:i+3]:
                return False
    return True


def motion(first, later, center):
    """Ignore the title bar, pointer and all changes outside the animated disk."""
    if center is None or window(later) != center:
        return 0
    x, y = center
    return changed(first, later, (x-160, y-160, x+160, y+160))


def stationary_motion(capture):
    """Use a separate, fixed-position pair after the shell opening transition."""
    for _ in range(5):
        still = capture("stable")
        center = window(still)
        if center is None:
            continue
        ratio = motion(still, capture("moving"), center)
        if ratio > .12:
            return center, ratio
    raise ValueError("no animation inside the stationary Weston client")


def lifecycle(before, running, after, *, sectors=desktop_usb.SECTORS, programs=1):
    """Require one release job between the Files gesture and a single Escape."""
    USB["cold"](before, sectors=sectors, programs=programs)
    USB["boot_state"](running, sectors=sectors, programs=programs)
    if not running.startswith(before) or not after.startswith(running):
        raise ValueError("release session changed")
    rows = [row for row in after.splitlines() if row.startswith((USB["LOAD"], USB["WINDOW"], EXIT))]
    if len(rows) != 3 or rows[1] not in running or rows[2] not in after[len(running):]:
        raise ValueError("unexpected activation, window or exit order")
    job = re.fullmatch(USB["LOAD"] + r"pid=([1-9]\d*) mapping\+image=\d+ms sdk_pages=0", rows[0])
    if not job:
        raise ValueError("expected one private desktop job")
    pid = int(job[1])
    if (not re.fullmatch(USB["WINDOW"] + rf"pid={pid} mount_ms=\d+", rows[1])
            or not re.fullmatch(EXIT + rf"0 slices=\d+ pid={pid} ap_ticks=\d+ ap_calls=\d+", rows[2])
            or any(after.count(tag) != 1 for tag in (USB["LOAD"], USB["WINDOW"], EXIT))
            or after.count("desktop-volume: programs=") != 1
            or any(tag in after for tag in ("desktop: load elf ", "[app] elf:", "unowned frame"))):
        raise ValueError("job failed or changed identity")
    USB["boot_state"](after.replace(rows[2], "", 1), sectors=sectors, programs=programs)
    return pid


def verify_reads(baseline, observed):
    """QEMU counts the whole protected device, including filesystem metadata."""
    size, count = (b - a for a, b in zip(baseline, observed, strict=True))
    if size < PROGRAM[0] or size % 512 or not 0 < count <= size // 512:
        raise ValueError("missing USB reads or invalid device counters")
    return size, count


def exercise(qmp, out, root, verifier, *, path, pins, usb_profile=False, sample=None,
             reader_sample=None, delivery=None):
    sectors = desktop_usb.SECTORS if sample is None else fat.sectors(sample, pins)
    if delivery:
        sectors = delivery["fat32"]["sectors"]
    checked = {} if sample is None and not delivery else {"sectors": sectors}
    programs = 1
    if DISK["MAIN"] in pins:
        programs = checked["programs"] = 2
    serial = root / "serial.log"
    key, _, capture, _ = actions(qmp, out, root, verifier, "small")
    selected = None

    def remember(name, **kwargs):
        nonlocal selected
        frame = capture(name, **kwargs)
        if name == "selected":
            selected = frame
        return frame

    before, target = USB["select"](qmp, serial, key, remember, name=path.name, run_button=True, **checked)
    if selected is None:
        raise ValueError("missing Files reference before Run")
    baseline = DISK["media_stats"](qmp, operations=True)
    start, released = USB["press_run"](qmp, target, serial, before, **checked)
    print("pressed Files Run", path, flush=True)

    def wait(marker, timeout, interval=.025):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            text = serial.read_text(errors="replace")
            complete = text[:text.rfind("\n") + 1]
            if marker in complete:
                return
            USB["boot_state"](complete, sectors=sectors, programs=programs)
            time.sleep(interval)
        raise TimeoutError(f"missing {marker}")

    early = desktop_opening.Opening() if usb_profile and reader_sample is None else None
    wait(USB["WINDOW"], 240)
    opened = time.monotonic_ns()
    deadline = time.monotonic() + 60
    previous = None
    while time.monotonic() < deadline:
        first, sample_time = capture("first", settle=False, timed=True)
        visible = sample_time.finish
        if early is not None:
            early.add(first, sample_time)
        center = window(first)
        if center:
            break
        previous = sample_time
    else:
        raise TimeoutError("no Weston frame on the desktop")
    # Keep the first visible sample and time even if the window was still
    # scaling. Only compare stationary frames for the animation assertion.
    first_center = center
    events = dict(press_to_first_frame=frame_timing.bounds(start, previous, sample_time),
                  release_to_first_frame=frame_timing.bounds(released, previous, sample_time))
    first_bytes, first_operations = verify_reads(baseline, DISK["media_stats"](qmp, operations=True))
    center, ratio = stationary_motion(capture)
    running = serial.read_text(errors="replace")
    USB["boot_state"](running, sectors=sectors, programs=programs)
    pressed = time.monotonic_ns()
    # The convenience key helper sleeps after sending. Observe the first
    # complete exit line immediately, including exits before key release.
    qmp.call("send-key", keys=[dict(type="qcode", data="esc")], **{"hold-time": 55})
    wait(EXIT, 60, interval=.002)
    exited = time.monotonic_ns()
    deadline = time.monotonic() + 30
    previous = None
    while time.monotonic() < deadline:
        closed, sample_time = capture("closed", settle=False, timed=True)
        gone = sample_time.finish
        if restored(selected, closed, center):
            break
        previous = sample_time
    else:
        raise TimeoutError("window remained visible after exit")
    events["escape_to_closed"] = frame_timing.bounds(pressed, previous, sample_time)
    if not start < released < opened < visible < pressed < exited <= gone:
        raise ValueError("window remained open or host observations reordered")
    final = serial.read_text(errors="replace")
    pid = lifecycle(before, running, final, sectors=sectors, programs=programs)
    modules = sum(pin[0] for _, _, _, pin, _ in USB["FILES"]["COMPONENTS"])
    guest = profile.read(before, running, pid, 0, modules, expected=usb_profile, final=final)
    proof = reader.read(before, running, guest, final=final,
                        expected=reader_sample is not None and reader_sample.endswith("-compact-reader"))
    reads, operations = verify_reads(baseline, DISK["media_stats"](qmp, operations=True))
    if reads < first_bytes or operations < first_operations:
        raise ValueError("USB statistics went backwards after the first frame")
    medium = root / "packages.img"
    BUILD["require_archive_only"](desktop_usb.partition(medium), embedded=BUILD["VOLUME"] not in pins)
    for name, pin in pins.items():
        if BUILD["readback"](medium, name) != pin:
            raise ValueError("USB files changed during the run")
    report = dict(program=str(path), program_bytes=PROGRAM[0], sha256=PROGRAM[1], pid=pid,
                  efi_sha256=pins[BUILD["LOADER"]][1], system_archive=BUILD["VOLUME"] in pins,
                  launched_from="files", run_clicks=1, escape_strokes=1, exit=0, network=False,
                  device_writes=0, device_reads_after_selection_bytes=reads,
                  device_read_operations_after_selection=operations,
                  device_reads_through_first_frame_bytes=first_bytes,
                  device_read_operations_through_first_frame=first_operations,
                  first_center=first_center, center=center, changed_fraction=round(ratio, 5),
                  host_observed_ns=dict(press_to_window_log=opened-start, run_hold=released-start,
                                        press_to_first_frame=visible-start,
                                        release_to_first_frame=visible-released,
                                        escape_to_exit_log=exited-pressed, escape_to_closed=gone-pressed))
    frame_timing.add(report, events)
    fat.frame_bounds(report)
    if early is not None:
        report["opening"] = early.report(out, start, released, visible, first_center)
    if delivery:
        size = delivery["image_bytes"]
        if BUILD["identify"](medium, size) != (size, delivery["image_sha256"]):
            raise ValueError("delivery changed during the run")
        report.update(delivery)
    if guest:
        report["guest_start"] = guest
    if sample is not None:
        report.update(sample=sample, fat32=fat.layout(medium, sample, pins))
        fat.measurements(report, sample, pins)
    if reader_sample is not None:
        report.update(sample=reader_sample, fat32=fat.read_layout(medium, desktop_usb.SECTORS))
        fat.observations(report, reader_sample, pins, desktop_usb.SECTORS)
        if proof:
            report["private_reader"] = proof
    (out / "results.json").write_text(json.dumps(report, indent=2) + "\n")
    print("DESKTOP_SMALL_FILES_PASS", json.dumps(report), flush=True)


def stage_delivery(image, inputs, pins):
    """Copy a pinned standalone demo into the disposable read-only boot fixture."""
    source, digest = inputs
    source = Path(source)
    sizes = {name: size for name, (size, _) in pins.items()}
    sectors = desktop_usb.compact_sectors(sizes)
    length = (2 * desktop_usb.START + sectors) * 512
    if not re.fullmatch("[0-9a-f]{64}", digest) or BUILD["file_size"](source) != length:
        raise ValueError("wrong delivery size or digest syntax")
    with source.open("rb") as original, image.open("xb") as copy:
        remaining = length
        while remaining:
            data = original.read(min(remaining, 1024 * 1024))
            if not data:
                raise ValueError("incomplete delivery")
            copy.write(data)
            remaining -= len(data)
        if original.read(1):
            raise ValueError("delivery grew while it was copied")
    if BUILD["identify"](image, length) != (length, digest):
        raise ValueError("wrong delivery digest")
    layout = fat.read_layout(image, sectors)
    BUILD["require_archive_only"](desktop_usb.partition(image), embedded=BUILD["VOLUME"] not in pins)
    for name, pin in pins.items():
        if BUILD["readback"](image, name) != pin:
            raise ValueError("wrong file in delivery")
    receipt = dict(image_sha256=digest, image_bytes=length, fat32=layout)
    if DISK["MAIN"] in pins:
        receipt.update(telegram_sha256=pins[DISK["MAIN"]][1], system_sha256=pins[BUILD["VOLUME"]][1])
    return receipt


def boot_trial(args):
    sample = getattr(args, "fat_sample", None)
    reader_sample = getattr(args, "reader_sample", None)
    verify = getattr(args, "verify_image", None)
    launch = getattr(args, "run_telegram", False)
    telegram = getattr(args, "verify_telegram", False) or launch
    if telegram and verify is None:
        raise ValueError("verification with Telegram requires --verify-image")
    delivery = {}
    if verify is not None and (sample is not None or reader_sample is not None or args.system is not None
                               or getattr(args, "usb_profile", False) or args.program.name != NAME):
        raise ValueError("image verification requires an ordinary standalone desktop boot")
    if reader_sample is not None and (reader_sample not in reader.SAMPLES or sample is not None
                                      or args.out.name != reader_sample or args.cpu_accelerator != "kvm"
                                      or args.system is not None or args.program.name != NAME
                                      or not getattr(args, "usb_profile", False)):
        raise ValueError("reader comparison needs KVM, one measured USB profile and the original name")
    if sample is not None and (sample not in fat.SAMPLES or args.out.name != sample
                               or args.cpu_accelerator != "kvm"
                               or args.system is not None or args.program.name != NAME
                               or getattr(args, "usb_profile", False)):
        raise ValueError("FAT comparison needs one pinned original on an ordinary compact boot")
    if args.program.name not in NAMES:
        raise ValueError(f"use {NAME} or the short name shm")
    DISK["validate"](args.program, PROGRAM)
    path = PurePosixPath(BUILD["program_path"](args.program))
    pins = {}

    def media(image):
        if pins:
            raise ValueError("one fresh USB boot required")
        BUILD["file_size"](args.efi)
        with args.efi.open("rb") as source, mmap.mmap(source.fileno(), 0, access=mmap.ACCESS_READ) as loader:
            if loader.find(args.program.read_bytes()) >= 0:
                raise ValueError("client is already embedded in EFI")
            expected = {BUILD["LOADER"]: (len(loader), sha256(loader).hexdigest()), str(path): PROGRAM}
        if args.system is not None or telegram:
            expected[BUILD["VOLUME"]] = DISK["SYSTEM"]
        if telegram:
            expected[DISK["MAIN"]] = DISK["PROGRAM"]
        if verify is not None:
            delivery.update(stage_delivery(image, verify, expected))
            pins.update(expected)
            return
        options = {"compact_fat": True} if sample and sample.endswith("-compact") else {}
        result = BUILD["build"](image, args.efi, args.system, None, [args.program], **options)
        files = result["files"]
        if sample is not None:
            layout = fat.layout(image, sample, expected)
            if options and result["fat32"] != layout:
                raise ValueError("compact FAT geometry changed after publication")
        if files != {name: dict(bytes=size, sha256=digest) for name, (size, digest) in expected.items()}:
            raise ValueError("unexpected boot medium or wrong client")
        pins.update(expected)

    args.pkg = media
    if launch:
        # Use the same pinned copy and count as the Weston proof. The normal
        # Telegram test requires a visible transition from Welcome to Login.
        return lambda *a: USB["exercise"](
            *a, run_button=True, full_system=True, delivery=delivery,
            emulated_cpu=args.cpu_accelerator == "tcg")
    return lambda *a: exercise(*a, path=path, pins=pins, sample=sample,
                               reader_sample=reader_sample, delivery=delivery,
                               usb_profile=getattr(args, "usb_profile", False))


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--program", required=True, type=Path)
    parser.add_argument("--system", type=Path, help="optionally include the pinned desktop.tar")
    parser.add_argument("--usb-profile", action="store_true",
                        help="verify launch stages for a client using only embedded libraries")
    parser.add_argument("--verify-image", nargs=2, metavar=("FILE", "SHA256"),
                        help="test a published compact image byte-for-byte instead of assembling one")
    parser.add_argument("--run-telegram", action="store_true",
                        help="launch Telegram and verify its login form on the pinned two-program image")
    parser.add_argument("--verify-telegram", action="store_true",
                        help="also require the pinned desktop.tar and Telegram on the published image")
    parser.add_argument("--fat-sample", choices=fat.SAMPLES,
                        help="check an ordinary or compact mirrored volume in a fresh release pair")
    parser.add_argument("--reader-sample", choices=reader.SAMPLES,
                        help="compare two profiled boots with only the pinned reader mapping changed")
    args = parser.parse_args()
    if args.usb_profile and args.system is not None:
        parser.error("--usb-profile requires a client-only USB medium")
    run(args, boot_trial(args), network=False, cpus=1, memory_mib=3072, usb_boot=True)
