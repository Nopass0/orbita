"""Fetch only a named, size-bounded input with a known SHA-256 digest."""
import hashlib
from pathlib import Path
import tempfile
import urllib.request
from urllib.parse import urlparse


def download(folder: Path, length: int, digest: str, url: str) -> Path:
    name = urlparse(url).path.rsplit("/", 1)[1]
    if not name or name in (".", "..") or "\\" in name:
        raise ValueError("invalid package name")
    path = folder / name
    def check(candidate: Path):
        with candidate.open("rb") as stream:
            if candidate.stat().st_size == length and hashlib.file_digest(stream, "sha256").hexdigest() == digest:
                return
        raise ValueError(f"incorrect size or hash for {name}")

    if not path.exists():
        print("Downloading", name, flush=True)
        with tempfile.TemporaryDirectory(dir=folder) as work:
            part = Path(work) / "package"
            with urllib.request.urlopen(url, timeout=90) as source, part.open("xb") as output:
                remaining = length + 1
                while remaining:
                    data = source.read(min(remaining, 128 << 10))
                    if not data:
                        break
                    output.write(data)
                    remaining -= len(data)
            check(part)
            part.replace(path)
    else:
        check(path)
    return path
