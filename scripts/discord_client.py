"""Static inventory of a pinned official desktop archive. Application code is never executed."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile

import deb_command as deb
import discord_asar_report as asar
import discord_module_report as module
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
    # Ubuntu's python3-brotli is only needed when working with the Brotli distribution.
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


def linkage(path, layout=None):
    """Report shapes only. Search strings never become paths or launch policy."""
    layout = layout or source_layout.summarize(path)
    dynamic = (layout or {}).get("dynamic")
    if not dynamic or not layout["pie"] or not 1 <= dynamic["needed"] <= 64:
        return None
    with path.open("rb") as stream:
        stream.seek(dynamic["offset"])
        rows = stream.read(dynamic["bytes"])
        if len(rows) != dynamic["bytes"]:
            return None
        entries = {tag: [] for tag in (1, 5, 10, 15, 29, 30, 0x6FFFFFFB)}
        for tag, value in source_layout.TAG.iter_unpack(rows):
            if not tag:
                break
            if tag in entries:
                entries[tag].append(value)
        if (len(entries[1]) != dynamic["needed"] or len(entries[5]) != 1 or len(entries[10]) != 1
                or any(len(entries[key]) > 1 for key in (15, 29, 30, 0x6FFFFFFB))):
            return None
        length = entries[10][0]
        owner = source_layout.owner(layout["spans"], entries[5][0], length)
        if owner is None or layout["spans"][owner["owner"]]["flags"] != 4:
            return None
        start = layout["spans"][owner["owner"]]["offset"] + owner["before"]

        def string(offset):
            if not 0 < offset < length:
                return None
            stream.seek(start + offset)
            raw, end, _ = stream.read(min(256, length - offset)).partition(b"\0")
            return raw if end else None

        def search(tag):
            if not entries[tag]:
                return "absent"
            value = string(entries[tag][0])
            return {b"$ORIGIN": "origin", b"${ORIGIN}": "braced_origin", None: "invalid"}.get(value, "other")

        names = [string(offset) for offset in entries[1]]
        if not all(names):
            return None
        flags = next(iter(entries[30]), 0)
        flags1 = next(iter(entries[0x6FFFFFFB]), 0)
        return dict(needed=len(names), repeated=len(names) - len(set(names)),
                    linker=names.count(deb.LINKER.encode("ascii")),
                    flags_accepted=flags & ~8 == 0, flags1_accepted=flags1 & ~1 == 0x08000000,
                    rpath=search(15), runpath=search(29),
                    suffix_bytes=length - min(entries[1] + entries[15] + entries[29]))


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
                needed=needs, layout=layout, reader=reader,
                linkage=linkage(path, layout) if role == "program" else None, **identity)


def private_reader(path, image):
    """An additional static check, never a substitute for the ordinary decision."""
    from discord_client_release import NAME, PROGRAM, PAGE_TABLE_SHA256
    if image["name"] != NAME:
        return
    if (image["role"] != "program" or not image["executable_mode"]
            or (image["bytes"], image["sha256"]) != PROGRAM
            or image["page_table_sha256"] != PAGE_TABLE_SHA256):
        raise ValueError("unreviewed private program")
    image["origin_reader"] = source_reader_probe.probe(path, image["layout"], origin=True)


def archive_members(raw, visit):
    """Present each distinct regular entry. A link can never become a file or a parent."""
    seen = set()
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
            visit(key, item, archive)
    return counts


def inventory(raw, work, *, module_report=False):
    images, data = [], {}
    related = {}

    def inspect_member(key, item, archive):
        name = key.as_posix()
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
                image = dict(name=key.name, **inspect_image(path, item))
                if module_report and key.name == module.NAME:
                    image["module"] = module.inspect(path, image)
                elif module_report and key.name == module.ADDON:
                    if "addon" in related:
                        raise ValueError("duplicate native addon")
                    receipt = module.inspect_addon(path, image)
                    if summary := linkage(path, image["layout"]):
                        receipt["imports"] = {field: summary[field] for field in
                                              ("needed", "repeated", "linker", "rpath", "runpath")}
                    image["addon"] = receipt
                    related["addon"] = (key, receipt)
                elif module_report:
                    private_reader(path, image)
                    if "origin_reader" in image:
                        if "owner" in related:
                            raise ValueError("duplicate origin owner")
                        related["owner"] = key
                images.append(image)
                path.unlink()
            elif suffix := next((s for s in DATA if name == s or name.endswith("/" + s)), None):
                if suffix in data:
                    raise ValueError("ambiguous client resource")
                if module_report and suffix == "resources/app.asar":
                    data[suffix] = asar.inspect(stream, head, item.size)
                    return
                digest = hashlib.sha256(head)
                total = len(head)
                while chunk := stream.read(1 << 20):
                    total += len(chunk)
                    digest.update(chunk)
                if total != item.size:
                    raise ValueError("incomplete client resource")
                data[suffix] = dict(bytes=total, sha256=digest.hexdigest())

    counts = archive_members(raw, inspect_member)
    if not images:
        raise ValueError("no desktop images")
    if module_report and sum("module" in image for image in images) != 1:
        raise ValueError("expected one private library")
    if "addon" in related:
        if "owner" not in related:
            raise ValueError("missing native addon owner")
        member, receipt = related["addon"]
        receipt["placement"] = module.addon_location(related["owner"], member)
    return dict(counts=counts, images=images, resources=data)


def fetch(work):
    """Recheck vendor bytes before any decompression or archive parsing."""
    source = work / "distribution"
    download = upstream.download(URL, (HOST,), source, PACKED)
    if (download["host"] != HOST or download["sha256"] != SHA256
            or not 0 < download["bytes"] == source.stat().st_size <= PACKED
            or deb.digest(source) != SHA256):
        raise ValueError("unreviewed desktop distribution")
    return source, download


def inspect(*, module_report=False):
    with tempfile.TemporaryDirectory(prefix="orbita-client-") as folder:
        work = Path(folder)
        source, download = fetch(work)
        with tempfile.TemporaryFile(dir=work) as raw:
            size = unpack(source, raw)
            result = inventory(raw, work, module_report=module_report)
        return dict(version=VERSION, download=download, archive_bytes=size,
                    scope="static", launched=False, **result)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--module-report", action="store_true",
                        help="inspect the pinned archive and check the library and native addon with source_module")
    args = parser.parse_args()
    report = inspect(module_report=args.module_report)
    with args.output.open("x", encoding="utf-8") as output:
        json.dump(report, output, indent=2)
        output.write("\n")
