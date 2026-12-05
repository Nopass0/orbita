"""Check the native std package's observable results in an Orbita serial log."""
import argparse
from pathlib import Path


def verify(log):
    for marker in (
        "UEFI entry reached",
        "upstream std: serde_json, HashMap, streaming file and UTF-8 passed",
        "upstream std: elapsed=",
        "autorun3 std-demo exit=0 ring3",
    ):
        if log.count(marker) != 1:
            raise ValueError(f"expected one occurrence of {marker!r}")
    if "autorun std-demo exit=" in log or "PANIC:" in log or "[panic]" in log:
        raise ValueError("unexpected legacy execution or guest panic")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("serial", type=Path)
    args = parser.parse_args()
    try:
        verify(args.serial.read_text(errors="replace"))
    except (OSError, ValueError) as exc:
        parser.exit(1, f"{exc}\n")
    print("Upstream std passed in Orbita ring 3")
