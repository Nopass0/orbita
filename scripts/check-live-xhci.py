#!/usr/bin/env python3
"""Validate a QEMU Live USB boot and its expected USB controller inventory."""

import argparse
import re
import sys
from pathlib import Path

BDF = r"[0-9a-f]{2}:[01][0-9a-f]\.[0-7]"
LIVE_MARKER = "Orbita OS: live USB (RAM-only; storage drivers disabled, changes are not saved)"
DESKTOP_MARKER = "Orbita OS: gui first frame (software)"
XHCI_ID = ("1b36", "000d")
EHCI_ID = ("8086", "24cd")
HEX_BAR = r"0x[1-9a-f][0-9a-f]*"
XHCI_INVENTORY = re.compile(
    rf"  pci xhci 0000:(?P<bdf>{BDF}) 1b36:000d mmio64 BAR0=(?P<bar>{HEX_BAR}) \(inventory only\)"
)
USB_ROW = re.compile(
    rf"  pci #\d+ (?P<bdf>{BDF}) vendor=(?P<vendor>[0-9a-f]{{4}}) "
    r"device=(?P<device>[0-9a-f]{4}) class=usb-controller \(0c:03\)(?P<flags>.*)"
)
XHCI_BAR_TOKEN = re.compile(rf"bar0=Mmio64@({HEX_BAR})")
EXTENDED = re.compile(
    r"xhci (firmware probe|post-firmware|page-root audit|PAT entry audit|MTRR default audit):",
    re.IGNORECASE,
)


def validate(lines, *, ehci_only=False, xhci_only=False):
    if ehci_only and xhci_only:
        raise ValueError("Conflicting single-controller modes")
    inventory = None
    live = []
    desktop = []
    controllers = {}
    last_inventory_line = -1
    for index, raw in enumerate(lines):
        line = raw.rstrip("\r\n")
        if line == LIVE_MARKER:
            live.append(index)
        if line == DESKTOP_MARKER:
            desktop.append(index)
        if EXTENDED.search(line):
            raise ValueError("Live USB reported an xHCI diagnostic beyond inventory")
        if "  pci xhci " in line:
            match = XHCI_INVENTORY.fullmatch(line)
            if match is None or inventory is not None:
                raise ValueError("Unexpected or duplicate xHCI inventory in Live USB")
            inventory = (match["bdf"], match["bar"])
            last_inventory_line = index
        if "class=usb-controller (0c:03)" in line:
            match = USB_ROW.fullmatch(line)
            if match is None:
                raise ValueError("Malformed USB controller row in Live USB")
            identity = (match["vendor"], match["device"])
            if identity in controllers or any(row["bdf"] == match["bdf"] for row in controllers.values()):
                raise ValueError("Duplicate USB controller identity or slot in Live USB")
            controllers[identity] = match
            last_inventory_line = index

    if len(live) != 1 or len(desktop) != 1 or live[0] >= desktop[0]:
        raise ValueError("Expected one RAM-only boot followed by one software desktop")
    if last_inventory_line > desktop[0]:
        raise ValueError("Unexpected USB controller inventory after the first frame")
    if ehci_only:
        expected = {EHCI_ID}
        expected_text = "only one QEMU EHCI"
    elif xhci_only:
        expected = {XHCI_ID}
        expected_text = "only one QEMU xHCI"
    else:
        expected = {XHCI_ID, EHCI_ID}
        expected_text = "one QEMU xHCI and one QEMU EHCI"
    if set(controllers) != expected or (inventory is not None) != (XHCI_ID in expected):
        raise ValueError(f"Expected {expected_text} in Live USB")
    if XHCI_ID not in expected:
        return
    xhci = controllers[XHCI_ID]
    bar_tokens = [token for token in xhci["flags"].split() if token.startswith("bar0=")]
    bar = XHCI_BAR_TOKEN.fullmatch(bar_tokens[0]) if len(bar_tokens) == 1 else None
    if bar is None or inventory != (xhci["bdf"], bar[1]):
        raise ValueError("xHCI BAR or slot disagrees with the Live USB PCI row")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--ehci-only", action="store_true", help="verify a completed boot without xHCI")
    mode.add_argument("--xhci-only", action="store_true", help="verify a completed boot without EHCI")
    args = parser.parse_args()
    try:
        with args.log.open(encoding="ascii", errors="replace") as log:
            validate(log, ehci_only=args.ehci_only, xhci_only=args.xhci_only)
    except (OSError, ValueError) as error:
        sys.exit(str(error))


if __name__ == "__main__":
    main()
