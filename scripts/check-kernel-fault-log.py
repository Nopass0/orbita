#!/usr/bin/env python3
"""Classify an already captured smoke log without echoing raw fault details."""

import re
import sys
from pathlib import Path

LIMIT = 2 * 1024 * 1024
FAULT = re.compile(rb"^Orbita OS FAULT: [^\r\n]*?\bcs=0x([0-9a-fA-F]{1,4})(?:[ \t]|$)")


def contains_kernel_fault(data):
    """Return true only for a line from the exception log in kernel mode."""
    for line in data.splitlines():
        match = FAULT.match(line)
        if match is not None and int(match.group(1), 16) & 3 == 0:
            return True
    return False


def main():
    if len(sys.argv) != 2:
        return 2
    try:
        with Path(sys.argv[1]).open("rb") as log:
            data = log.read(LIMIT + 1)
    except OSError:
        return 2
    if len(data) > LIMIT:
        return 2
    if not contains_kernel_fault(data):
        return 1
    print("Kernel-mode fault recorded before the smoke check completed; see the saved serial log.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
