"""One explicit Files internet grant to the pinned original launcher and updater.

Only pre-approval Files frames leave the temporary guest directory. Never
publish online pixels, logs, names, endpoints, credentials or protocol bodies.
Only the recognisable paused Setup dialog receives Retry and Cancel.
"""
from functools import partial
import json
from pathlib import Path
import runpy
import shutil
import tempfile
import time

import desktop_files_public as public
import desktop_files_tcp as files
import desktop_release as release
import desktop_resource_counts as resources
import desktop_setup
import desktop_usb
import gui_fixture

OFFLINE = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-release.py")))
APP = release.private.PARENT
CONFIG = (60, "ea9134c90b6788a6f2318a31c67de349cb67a27da7c318d18b1b8386834001a1")
FRAMES = ("release-selected.ppm", "release-consent.ppm")


def media(image, *, efi, program, pins, first=()):
    """Use the same immutable image and pair validation as the offline test."""
    if pins:
        raise ValueError("expected a single fresh image")
    data, tools = release.resources_for(APP, program), release.tools_for(APP, program)
    report = files.BUILD["build"](image, efi, None, None, [program], resources=data, tools=tools, first=first)
    pins.update({key: (row["bytes"], row["sha256"]) for key, row in report["files"].items()})
    OFFLINE["verify_inputs"](pins, APP, program, data, tools)
    if pins.get(f"/programs/{APP}.files/launcher.conf") != CONFIG:
        raise ValueError("unreviewed launcher configuration")


def receipt(before, after):
    """Bind the one close to its one source launch, including a Setup cancellation."""
    files.USB["cold"](before)
    desktop_usb.require_protected(after)
    if (after.count("UEFI entry reached") != 1 or public.TAG in before or files.EXIT in before
            or not after.startswith(before)):
        raise ValueError("unexpected prior launch or reboot")
    job = OFFLINE["observe"](before, after, final=True)
    visible = {k: v for k, v in job.items()
               if k in ("pid", "mapping_ms", "mount_ms", "exit", "slices", "wait", "child_io")}
    report = dict(job=visible, failure="failure" in job or "window_stop" in job,
                  resource_counts=resources.parse(before, after, job, retained=True),
                  tcp=None, bidirectional=False)
    tail = after[len(before):]
    if public.TAG not in tail:
        return report
    if (tail.count(public.TAG) != 1 or "exit" not in job or "mount_ms" not in job
            or not tail.index(files.WINDOW) < tail.index(public.TAG) < tail.index(files.EXIT)):
        raise ValueError("misplaced network receipt")
    row = next(line for line in tail.splitlines() if public.TAG in line)
    totals = public.counters(row, job["pid"])
    report.update(tcp=totals, bidirectional=public.observed(totals))
    return report


def exercise(qmp, out, root, verifier, *, dest, pins, result):
    serial = root / "serial.log"
    key, _, capture, _ = gui_fixture.actions(qmp, out, root, verifier, "release")
    _, target = files.USB["select"](qmp, serial, key, capture, name=APP)
    selected = gui_fixture.gui["read_ppm"](out / FRAMES[0])
    files.consent(qmp, target, key, capture, True)
    before = serial.read_text(errors="replace")
    files.USB["cold"](before)
    if public.TAG in before or files.EXIT in before:
        raise ValueError("unexpected launch before consent")
    for name in FRAMES:
        shutil.copyfile(out / name, dest / name)
    baseline = files.CLIENT["media_stats"](qmp, operations=True)
    start = time.monotonic_ns()
    key("ret")
    setup = desktop_setup.Setup(selected, start)
    deadline = start + 60_000_000_000
    # Give the original request time to settle. Re-detect after Retry.
    allow_input = start + 10_000_000_000
    closed = False
    while time.monotonic_ns() < deadline:
        job = OFFLINE["observe"](before, serial.read_text(errors="replace"))
        if "exit" in job and len(setup.report["presses"]) != 2:
            break
        if time.monotonic_ns() >= allow_input and not closed:
            frame, stamp = capture("private", settle=False, timed=True)
            action = setup.observe(job, frame, stamp)
            if action:
                # Do not hold a button across two periodic GUI reports to
                # capture an unpublished frame. Detection still needs two
                # independent samples before each gesture.
                setup.press(qmp, action, None)
                allow_input = time.monotonic_ns() + (8_000_000_000 if action == "retry" else 0)
            if setup.report["returned"]:
                break
        if not closed and "exit" not in job and "mount_ms" in job and time.monotonic_ns() > deadline - 12_000_000_000:
            key("alt", "f4")
            closed = True
        time.sleep(.25)
    after = serial.read_text(errors="replace")
    reads, commands = (b-a for a, b in zip(baseline, files.CLIENT["media_stats"](qmp, operations=True), strict=True))
    if min(reads, commands) < 0 or reads % 512:
        raise ValueError("invalid media counters")
    for name, pin in pins.items():
        if files.BUILD["readback"](root / "packages.img", name) != pin:
            raise ValueError("protected image changed")
    result.update(receipt(before, after))
    result.update(app=APP, network=True, approval_count=1, started_sign_in=False,
                  installation_confirmed=False, close_requested=closed, setup=setup.report,
                  disk_writes=0, device_bytes=reads, operations=commands,
                  elapsed_ns=time.monotonic_ns()-start, media=pins,
                  vendor_sha256=release.PROGRAMS[APP][0])


def main():
    parser = gui_fixture.arguments(__doc__)
    parser.add_argument("--updater-root", required=True, type=Path)
    parser.add_argument("--confirm-tool-network", action="store_true")
    args = parser.parse_args()
    if not args.confirm_tool_network or args.cpu_accelerator != "kvm":
        parser.error("requires --confirm-tool-network and KVM")
    dest = args.out.resolve()
    dest.mkdir(parents=True)
    pins, result = {}, {}
    args.pkg = partial(media, efi=args.efi, program=args.updater_root / APP, pins=pins)
    with tempfile.TemporaryDirectory(prefix="orbita-updater-") as path:
        args.out = Path(path) / "private"
        scenario = partial(exercise, dest=dest, pins=pins, result=result)
        gui_fixture.run(args, scenario, cpus=1, memory_mib=3072, network=False,
                        usb_boot=True, tool_internet=True)
    (dest / "results.json").write_text(json.dumps(result, indent=2) + "\n")
    if not result["bidirectional"] or result["failure"]:
        raise RuntimeError("two-way TCP without a client fault not confirmed, see numeric report")
    print("DESKTOP_TOOL_PUBLIC_TCP_PASS")


if __name__ == "__main__":
    main()
