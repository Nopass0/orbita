"""Require a unique native image-info result in a guest serial capture."""

import argparse
from pathlib import Path

RING3 = "ring3: fault-kill ok=true"
MARKERS = (
    "[app] orbita image probe: straight RGBA bytes matched (16 bytes)",
    "[app] orbita image probe: fitted preview matched opaque RGB bytes",
    "[app] orbita image probe: baseline JPEG matched exact RGB bytes (192 bytes)",
    "[app] orbita image probe: format selected from bytes without a suffix",
    "[app] orbita image probe: JPEG 4:2:0 colors and progressive rejection passed",
    "[app] orbita image probe: RGB bytes matched (18 bytes)",
    "[app] orbita image probe: 3x2 RGB8, bounded header and unchanged source",
    "autorun3 image-info-probe exit=0 ring3",
    "gui first frame (software)",
)


def verify(log: str) -> None:
    """Reject truncated, legacy, repeated or misordered guest output."""
    if log.count(RING3) != 1:
        raise ValueError("expected one ring-3 boundary")
    if ("autorun image-info-probe exit=" in log
            or any(t in log for t in ("PANIC:", "Orbita OS panic", "Exception Type"))):
        raise ValueError("unexpected legacy execution or guest failure")
    guest = log.split(RING3, 1)[1]
    for marker in MARKERS:
        if guest.count(marker) != 1:
            raise ValueError(f"expected one {marker!r} in ring 3")
    positions = tuple(map(guest.index, MARKERS))
    if tuple(sorted(positions)) != positions:
        raise ValueError("guest output arrived out of order")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("serial", type=Path)
    args = parser.parse_args()
    try:
        verify(args.serial.read_text(errors="replace"))
    except (OSError, ValueError) as error:
        parser.exit(1, f"{error}\n")
    print("Native PNG metadata and exact RGB/RGBA pixels verified in Orbita ring 3")
