"""Static inventory of a pinned official desktop archive. No code or scripts are run."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile

import deb_command as deb
import source_layout
import source_reader_probe
import upstream_apps as upstream


# Independently published pins, checked against the actual vendor download.
# flathub/com.discordapp.Discord@287f45fc496ac3a5df84f336abdfa19d66311d2f
# 4evy/nixcord@001a75c1bc6b5ed128498a854ad1b14690dc8474
VERSION = "1.0.177"
HOST = "stable.dl2.discordapp.net"
URL = f"https://{HOST}/distro/app/stable/linux/x64/{VERSION}/full.distro"
SHA256 = "8034713ee1e280a1bd2bef1f6a6402f15c8df55ba7312bddfe5e9e0242381ef0"
PACKED = 192 << 20
UNPACKED = 768 << 20
FILES = 4096
IMAGES = 64
DATA = ("icudtl.dat", "resources.pak", "snapshot_blob.bin", "v8_context_snapshot.bin",
        "chrome_100_percent.pak", "chrome_200_percent.pak", "locales/en-US.pak",
        "locales/ru.pak", "resources/app.asar", "resources/build_info.json")


def unpack(source, output):
    # Ubuntu's python3-brotli is only needed by this standalone inspection.
    import brotli
    decoder = brotli.Decompressor()
    total = 0
    with source.open("rb") as stream:
        while chunk := stream.read(1 << 14):
            if decoder.is_finished():
                raise ValueError("extra stream after the client")
            data = decoder.process(chunk)
            total += len(data)
            if total > UNPACKED or output.write(data) != len(data):
                raise ValueError("client archive exceeds unpacked budget")
    if not total or not decoder.is_finished():
        raise ValueError("incomplete compressed client")
    output.seek(0)
    return total


def inspect_image(path, item):
    # PATH is an internally generated regular file with no executable bits.
    layout = source_layout.summarize(path)
    role = "program" if layout and "interpreter" in layout else "unclassified"
    try:
        query = "program" if role == "program" else "library"
        needs = sorted(deb.needed(path, "client", role=query))
        if query == "library" and layout:
            role = "library"
    except (ValueError, subprocess.SubprocessError):
        needs = None
    with path.open("rb") as stream:
        identity = upstream.program_pages(stream, stream.read(20), item.size)
    # The only target executed here is the repository's digest-checked
    # reader. The distribution member is opened as read-only input.
    reader = source_reader_probe.probe(path, layout) if role == "program" else None
    return dict(bytes=item.size, executable_mode=bool(item.mode & 0o111), role=role,
                needed=needs, layout=layout, reader=reader, **identity)


def inventory(raw, work):
    seen, images, data = set(), [], {}
    counts = dict(regular=0, bytes=0, links=0, directories=0)
    with tarfile.open(fileobj=raw, mode="r:") as archive:
        for index, item in enumerate(archive):
            if index >= FILES:
                raise ValueError("client member limit")
            name = item.name.removeprefix("./")
            if item.isdir() and name in ("", "."):
                continue
            key = deb.relative(name)
            if key in seen:
                raise ValueError("duplicate client member")
            seen.add(key)
            if item.isdir():
                counts["directories"] += 1
                continue
            if item.issym() or item.islnk():
                counts["links"] += 1
                continue
            if not item.isreg() or item.issparse() or not 0 <= item.size <= deb.MAX_IMAGE:
                raise ValueError("invalid client member")
            counts["regular"] += 1
            counts["bytes"] += item.size
            if counts["bytes"] > UNPACKED:
                raise ValueError("client data budget")
            # Never materialize a package pathname. Even links inside the
            # archive cannot control what is read or written on the runner.
            with archive.extractfile(item) as stream:
                head = stream.read(20)
                if head.startswith(b"\x7fELF"):
                    if len(images) >= IMAGES or len(head) != 20 or not deb.label(key.name):
                        raise ValueError("invalid client image")
                    path = work / f"image-{len(images)}"
                    with path.open("xb") as output:
                        output.write(head)
                        shutil.copyfileobj(stream, output, 1 << 20)
                    if path.stat().st_size != item.size:
                        raise ValueError("incomplete client image")
                    images.append(dict(name=key.name, **inspect_image(path, item)))
                    path.unlink()
                elif suffix := next((s for s in DATA if name == s or name.endswith("/" + s)), None):
                    if suffix in data:
                        raise ValueError("ambiguous client resource")
                    digest = hashlib.sha256(head)
                    total = len(head)
                    while chunk := stream.read(1 << 20):
                        total += len(chunk)
                        digest.update(chunk)
                    if total != item.size:
                        raise ValueError("incomplete client resource")
                    data[suffix] = dict(bytes=total, sha256=digest.hexdigest())
    if not images:
        raise ValueError("no desktop images")
    return dict(counts=counts, images=images, resources=data)


def inspect():
    with tempfile.TemporaryDirectory(prefix="orbita-client-") as folder:
        work = Path(folder)
        source = work / "distribution"
        download = upstream.download(URL, (HOST,), source, PACKED)
        if (download["host"] != HOST or download["sha256"] != SHA256
                or not 0 < download["bytes"] == source.stat().st_size <= PACKED
                or deb.digest(source) != SHA256):
            raise ValueError("unreviewed desktop distribution")
        with tempfile.TemporaryFile(dir=work) as raw:
            size = unpack(source, raw)
            result = inventory(raw, work)
        return dict(version=VERSION, download=download, archive_bytes=size,
                    scope="static", launched=False, **result)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    report = inspect()
    with args.output.open("x", encoding="utf-8") as output:
        json.dump(report, output, indent=2)
        output.write("\n")
