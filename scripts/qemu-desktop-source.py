#!/usr/bin/env python3
"""Launch an unchanged Debian file via Files, with only built-in source libraries.

Give --system the same pinned build input as ORBITA_SOURCE_SYSTEM. It is used
only for inspecting the EFI on the host. No components, targeting information
or converted client are written to the guest disk.
"""
from pathlib import Path
import re
import runpy
import struct
import subprocess
import tempfile

from gui_fixture import arguments, run

HERE = Path(__file__).parent
WINDOW = runpy.run_path(str(HERE / "qemu-source-window.py"))
WAYLAND = WINDOW["WAYLAND"]
NAME = WINDOW["NAME"]
DIRECTORY = "/system/lib/x86-64"


def verify_payload(firmware, client, donor, modules, reader):
    """The EFI should include library files exactly once, never either client."""
    width, size = struct.unpack_from("<II", donor, 16)
    offset = 24 + width
    if not size or offset + size > len(donor):
        raise ValueError("invalid donor")
    if any(program in firmware for program in (client, donor[offset:offset + size])):
        raise ValueError("unexpected bundled client executable")
    if any(not blob or firmware.count(blob) != 1 for blob in (*modules, reader)):
        raise ValueError("missing or duplicated built-in component")


def no_external_system(verifier, disk):
    """Exit 3 is reserved for an absent directory. An I/O error is not proof."""
    result = subprocess.run([verifier, "list", disk, DIRECTORY], capture_output=True, timeout=20)
    if result.returncode != 3 or result.stdout or result.stderr:
        raise ValueError("external system directory or unable to verify the volume")


def verify_release(log, changed):
    """Correlate the release scheduler records. No source diagnostics required."""
    if (log.count("UEFI entry reached") != 1 or not .012 < changed <= 1
            or any(word in log for word in (*WAYLAND["BAD"], "source-", "native: Linux",
                                             "desktop: files source ", "desktop: builtin terminal",
                                             "packages: read on demand ", "shell-clock:",
                                             "linux: Wayland ", "compat offloaded"))):
        raise ValueError("not a single release boot and gesture")
    markers = ("desktop: load wayland ", "desktop: native window opened wayland ", "desktop job wayland ")
    rows = [line for line in log.splitlines() if line.startswith(markers)]
    if len(rows) != 3 or any(log.count(tag) != 1 for tag in markers):
        raise ValueError("expected exactly one desktop job")
    load = re.fullmatch(r"desktop: load wayland pid=([1-9]\d*) mapping\+image=\d+ms sdk_pages=0", rows[0])
    if not load:
        raise ValueError("missing private window admission")
    pid = int(load[1])
    mount = re.fullmatch(rf"desktop: native window opened wayland pid={pid} mount_ms=(\d+)", rows[1])
    stop = re.fullmatch(rf"desktop job wayland exit=0 slices=([1-9]\d*) pid={pid} ap_ticks=\d+ ap_calls=\d+", rows[2])
    if not mount or not stop:
        raise ValueError("missing native window or abnormal stop")
    return dict(program=NAME, launch_via="files", mode="normal", pid=pid, mount_ms=int(mount[1]),
                slices=int(stop[1]), exit=0, changed_fraction=round(changed, 5), escape_strokes=1)


def main():
    parser = arguments(__doc__)
    parser.add_argument("--program", type=Path, required=True)
    parser.add_argument("--system", type=Path, required=True)
    parser.add_argument("--diagnostic", action="store_true", help="also require test-source-window records")
    parser.add_argument("--noexec", action="store_true", help="check owner denial in the diagnostic test")
    WINDOW["PLAN"]["reader_arguments"](parser)
    args = parser.parse_args()
    if not args.diagnostic and (args.noexec or args.reader_profile != "baseline"):
        parser.error("select --diagnostic for a different reader profile or a negative test")
    WINDOW["PLAN"]["inspect"](args.pkg, embedded=True)
    with tempfile.TemporaryDirectory() as temp:
        directory = Path(temp).resolve()
        guest = directory / "guest"
        guest.mkdir()
        files = WINDOW["fixture"](directory, args.program, args.system, "normal")
        (directory / "old").rename(guest / "old")
        donor = WINDOW["LINK"]["input_file"](args.system, WINDOW["DONOR"])
        reader = runpy.run_path(str(HERE / "build-source-plan.py"))["reader"](directory)
        modules = [files[key] for key, *_ in WINDOW["COMPONENTS"]]
        verify_payload(args.efi.read_bytes(), files["old"], donor, modules, reader)
        mode = "noexec" if args.noexec else "normal"
        seed = "seed-source-local-denied=" if args.noexec else "seed-source-local="

        def exercise(qmp, out, root, verifier):
            no_external_system(verifier, root / "disk.img")
            WINDOW["exercise"](qmp, out, root, verifier, files=files, mode=mode, embedded=True,
                               reader_profile=args.reader_profile, batched=False, files_gesture=True,
                               builtin_check=no_external_system,
                               release_metrics=None if args.diagnostic else verify_release)

        run(args, exercise, cpus=1, seed=seed + str(guest))


if __name__ == "__main__":
    main()
