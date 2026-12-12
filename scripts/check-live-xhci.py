#!/usr/bin/env python3
"""Require xHCI inventory only in a QEMU Live USB serial log."""

import re
import sys
from pathlib import Path

XHCI_INVENTORY = re.compile(
    r"  pci xhci [0-9a-f:]+\.[0-7] 1b36:000d mmio64 BAR0=0x[1-9a-f][0-9a-f]* \(inventory only\)"
)
EXTENDED = re.compile(
    r"xhci (firmware probe|post-firmware|page-root audit|PAT entry audit|MTRR default audit):",
    re.IGNORECASE,
)


def validate(lines):
    inventory = 0
    usb_controllers = 0
    for raw in lines:
        line = raw.rstrip("\r\n")
        if EXTENDED.search(line):
            raise ValueError("Live USB reported an xHCI diagnostic beyond inventory")
        if "  pci xhci " in line:
            if not XHCI_INVENTORY.fullmatch(line):
                raise ValueError("Unexpected xHCI inventory device or BAR in Live USB")
            inventory += 1
        if "class=usb-controller (0c:03)" in line:
            usb_controllers += 1
    if inventory != 1 or usb_controllers != 2:
        raise ValueError(f"Expected one xHCI and one EHCI in Live USB, saw {inventory}/{usb_controllers}")


def main():
    if len(sys.argv) != 2:
        sys.exit("Usage: check-live-xhci.py SERIAL_LOG")
    try:
        with Path(sys.argv[1]).open(encoding="ascii", errors="replace") as log:
            validate(log)
    except (OSError, ValueError) as error:
        sys.exit(str(error))


if __name__ == "__main__":
    main()
