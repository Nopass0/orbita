#!/usr/bin/env python3
"""Check a failed reinstallation on a disposable disk across four cold boots."""

import argparse
from collections import Counter
from hashlib import sha256
import os
from pathlib import Path
import re
import runpy
import subprocess

manual = runpy.run_path(str(Path(__file__).with_name("qemu-manual-packages.py")))
run_boot = manual["run_boot"]
gui = manual["gui"]

PHASES = (
    ("/home/pkg-install.sh", "verify-installed-info-first", ()),
    ("/home/pkg-retry.sh", "verify-installed-info-retry", ("hello",)),
    ("/home/pkg-cold.sh", "verify-installed-info-cold", ("hello",)),
    ("/home/pkg-reboot.sh", "verify-installed-info-reboot", ("sysinfo",)),
)


def digest(path):
    with path.open("rb") as source:
        result = sha256()
        for block in iter(lambda: source.read(1024 * 1024), b""):
            result.update(block)
    return result.hexdigest()


PACKAGE_EXIT = re.compile(r"Orbita OS: app ([^\s]+) exited with code (-?[0-9]+)")


def verify_launches(lines, expected_apps, phase):
    """Every launched fixture must appear once with its exact expected status."""
    observed = Counter(
        (match[1], match[2])
        for line in lines
        if (match := PACKAGE_EXIT.fullmatch(line))
    )
    expected = Counter((app, "0") for app in expected_apps)
    assert observed == expected, (phase, observed, expected)


def appended_lines(before, after, phase):
    """Return complete phase records, ignoring an unfinished boot line."""
    assert after.startswith(before), f"{phase}: serial log changed before the phase"
    window = after[len(before):]
    if before and not before.endswith(b"\n"):
        _, _, window = window.partition(b"\n")
    if window and not window.endswith(b"\n"):
        window = window.rpartition(b"\n")[0]
    return window.decode(errors="replace").splitlines()


def run_phase(command, serial, script, expected_apps):
    before = serial.read_bytes()
    sync_count = gui["disk_sync_count"](serial)
    command(f"sh {script}")
    gui["wait_for_disk_sync"](serial, sync_count)
    verify_launches(appended_lines(before, serial.read_bytes(), script), expected_apps, script)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("qemu", "esp", "pkg", "code", "vars", "verifier", "output"):
        parser.add_argument(f"--{key}", required=True, type=lambda s: Path(s).resolve())
    parser.add_argument("--qemu-data", type=Path)
    args = parser.parse_args()
    args.output.mkdir()
    disk = args.output / "disposable-system.img"
    protected = (args.code, args.vars, args.pkg, args.esp / "EFI/BOOT/BOOTX64.EFI")
    before = tuple(map(digest, protected))
    environment = dict(
        os.environ,
        ORB_RETRY_HELLO_SNAPSHOT=str(args.output / "hello.original.orbexec"),
        ORB_RETRY_SYSINFO_SNAPSHOT=str(args.output / "sysinfo.original.orbexec"),
    )

    def verify(action):
        subprocess.run([args.verifier, action, disk], env=environment, check=True)

    verify("seed-installed-info")
    for index, (script, check, apps) in enumerate(PHASES, 1):
        run_boot(args, index, disk, lambda command, serial: run_phase(command, serial, script, apps))
        verify(check)
        if index == 1:
            verify("copy-installed-info-snapshot")
    assert before == tuple(map(digest, protected)), "a protected input changed"
    print("ORB_INSTALLED_INFO_FOUR_COLD_BOOTS_PASS")


if __name__ == "__main__":
    main()
