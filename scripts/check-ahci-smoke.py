#!/usr/bin/env python3
"""Validate a QEMU AHCI run using its serial log."""

import argparse
from pathlib import Path

COMMON = (
    "ahci-storage found at",
    "drivers registered=3 bound=3 failed=0",
    "orbitafs medium=",
    "e1000 up",
    "fault-kill ok=true",
    "gui first frame (software)",
)
WITH_PACKAGES = (
    "dhcp bound ok",
    "ahci esp disk found on port 1",
    "esp fat mounted",
    "pkg delivery staged",
    "autorun3 hello exit=0 ring3",
)
WITHOUT_PACKAGES = ("ahci esp disk not present (port 1)",)
ERROR_MARKERS = ("[panic]", "PANIC:", "Exception Type", "persistent disk unavailable")


def validate(serial, without_packages):
    """Return a list of missing or forbidden markers for the chosen disk profile."""
    required = COMMON + (WITHOUT_PACKAGES if without_packages else WITH_PACKAGES)
    absent = ("esp fat mounted", "pkg delivery staged", "autorun candidate") if without_packages else WITHOUT_PACKAGES
    errors = [f"missing: {marker}" for marker in required if marker not in serial]
    errors.extend(f"unexpected: {marker}" for marker in (*absent, *ERROR_MARKERS) if marker in serial)
    if serial.count("UEFI entry reached") != 1:
        errors.append("expected exactly one Orbita boot")
    return errors


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("serial", type=Path, help="QEMU serial log from one fresh boot")
    parser.add_argument("--without-packages", action="store_true", help="omit only the optional disk on AHCI port 1")
    args = parser.parse_args()
    errors = validate(args.serial.read_text(errors="replace"), args.without_packages)
    if errors:
        parser.exit(1, "\n".join(errors) + "\n")
    print("AHCI smoke OK")


if __name__ == "__main__":
    main()
