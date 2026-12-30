#!/usr/bin/env python3
"""Build a page table for the reviewed desktop executable, outside the USB file tree."""
import argparse
from pathlib import Path
from tempfile import TemporaryDirectory

PROGRAM = (279_234_536, "739bd108eee6ade6274f9baa72047ed0c82db78a5313c29f3313adca3b2718e2")
TABLE = (2_181_536, "62e3873a6f43eb0e1610abb49bc39fe7212bfbd3f81f43d5250b8cc4e3368548")


def publish(program, table):
    # Avoid importing the distribution tools in the launch fixtures that use PROGRAM.
    from desktop_release import write_pages

    if program.is_symlink() or not program.is_file() or program.stat().st_size != PROGRAM[0]:
        raise ValueError("expected a regular release executable of the reviewed size")
    with TemporaryDirectory(dir=table.parent) as root:
        verified = Path(root) / "pages"
        write_pages(program, PROGRAM, verified, TABLE)
        table.hardlink_to(verified)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("program", type=Path)
    parser.add_argument("table", type=Path)
    args = parser.parse_args()
    publish(args.program, args.table)


if __name__ == "__main__":
    main()
