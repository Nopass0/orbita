"""Validate an opt-in desktop profile, without extracting files or running code."""
import gzip
import hashlib
from pathlib import Path
import runpy
import sys
import tarfile


def verify(source, packages):
    """Accept only the flat, bounded package layout emitted by elf-fixture.py."""
    expected = {"archives/" + key: (size, digest) for key, size, digest, _ in packages}
    if not expected:
        raise ValueError("empty profile")
    metadata = {"test.args": 4096, "debug.trace": 0}
    with gzip.GzipFile(fileobj=source, mode="rb") as stream:
        while True:
            block = stream.read(512)
            if block == bytes(512):
                tail = stream.read(tarfile.RECORDSIZE + 1)
                # If the first end block finishes a record, tarfile emits
                # the second end block and padding as one complete record.
                if (len(tail) < 512 or len(tail) > tarfile.RECORDSIZE or len(tail) % 512
                        or (len(tail) == tarfile.RECORDSIZE and stream.tell() % tarfile.RECORDSIZE)
                        or any(tail)):
                    raise ValueError("invalid profile trailer")
                break
            info = tarfile.TarInfo.frombuf(block, encoding="utf-8", errors="strict")
            if info.type != tarfile.REGTYPE or info.size < 0:
                raise ValueError("only regular files are allowed")
            if info.name in metadata:
                if info.size > metadata.pop(info.name):
                    raise ValueError("oversized test metadata")
                digest = None
            else:
                item = expected.pop(info.name, None)
                if item is None or item[0] != info.size:
                    raise ValueError("unexpected package, duplicate or wrong size")
                digest = item[1]
            h = hashlib.sha256()
            remaining = info.size
            while remaining:
                data = stream.read(min(128 << 10, remaining))
                if not data:
                    raise ValueError("truncated package")
                h.update(data)
                remaining -= len(data)
            if digest and h.hexdigest() != digest:
                raise ValueError("profile artifact digest mismatch")
            padding = (-info.size) % 512
            if stream.read(padding) != bytes(padding):
                raise ValueError("invalid package padding")
        if expected:
            raise ValueError("missing profile package")


if __name__ == "__main__":
    fixture = runpy.run_path(str(Path(__file__).with_name("elf-fixture.py")))
    try:
        verify(sys.stdin.buffer, fixture["catalog"]([sys.argv[1]]))
    except (OSError, EOFError, ValueError, tarfile.TarError) as exc:
        sys.exit(f"invalid profile archive: {exc}")
