#!/usr/bin/env python3
"""Check WinGet's pinned Yandex.Browser package with the Orbita PE adapter.

Use a temporary, read-only input for the adapter. Never execute a downloaded
file on the host and never publish the proprietary package or its contents.
"""
from __future__ import annotations

import argparse
import hashlib
from pathlib import Path
import shutil
import subprocess
import tempfile
from typing import BinaryIO

# https://github.com/microsoft/winget-pkgs/blob/master/manifests/y/Yandex/Browser/26.12.1.2556/Yandex.Browser.installer.yaml
URL = "https://download.cdn.yandex.net/browser/int/26_12_1_2556_125589/en/Yandex.exe"
DIGEST = "4e9841648fbea2fdb15a3895d7e1050ab357515a6c4a69dadafedaa06be600f3"
CAP = 512 * 1024 * 1024


def verify(stream: BinaryIO, digest: str, limit: int = CAP) -> int:
    size = 0
    hasher = hashlib.sha256()
    while block := stream.read(256 * 1024):
        size += len(block)
        if size > limit:
            raise ValueError("Windows package exceeds the test limit")
        hasher.update(block)
    if size == 0 or hasher.hexdigest() != digest:
        raise ValueError("WinGet package digest mismatch")
    return size


def run(checker: Path, local: Path | None) -> None:
    with tempfile.TemporaryDirectory(prefix="orbita-win-") as temp:
        file = Path(temp) / "Yandex.exe"
        if local is None:
            subprocess.run([
                "curl", "--fail", "--silent", "--show-error", "--location",
                "--proto", "=https", "--max-redirs", "4", "--max-time", "180",
                "--max-filesize", str(CAP), "--output", str(file), URL,
            ], check=True, timeout=200)
        else:
            if not local.is_file() or local.stat().st_size > CAP:
                raise ValueError("invalid input")
            shutil.copyfile(local, file)
        with file.open("rb") as stream:
            size = verify(stream, DIGEST)
        file.chmod(0o400)
        print(f"WIN_VERIFIED version=26.12.1.2556 bytes={size} sha256={DIGEST}", flush=True)
        subprocess.run([str(checker.resolve(strict=True)), str(file)], check=True, timeout=60)
        # Identify embedded payloads for the second (application) check.
        # Only show names and lengths from the exact pinned distribution.
        tool = shutil.which("7zz") or shutil.which("7z")
        if tool:
            listing = subprocess.run([tool, "l", "-slt", "-ba", "--", str(file)],
                                     stdout=subprocess.PIPE, timeout=45, check=False)
            for line in listing.stdout.decode("utf-8", "replace").splitlines()[:2400]:
                if line.startswith(("Path = ", "Size = ")):
                    print("WIN_CONTAINER", ascii(line[:140]))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--checker", type=Path, required=True)
    parser.add_argument("--file", type=Path, help="already downloaded copy of the pinned package")
    args = parser.parse_args()
    run(args.checker, args.file)


if __name__ == "__main__":
    main()
