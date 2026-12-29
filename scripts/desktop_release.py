#!/usr/bin/env python3
"""Prepare pinned system modules or copy one unmodified desktop executable for an offline boot.

No package installation, executable conversion or application code on the host.
Only the three system libraries are converted to Orbita modules.
"""
import argparse
import hashlib
from pathlib import Path, PurePosixPath
import runpy
import tempfile

import deb_command as deb
import upstream_apps as upstream


EXTRA = runpy.run_path(str(Path(__file__).with_name("build-source-desktop-extra.py")))
RUNTIME = {
    "libgcc_s.so.1": ("deb-libgcc-s1", "c20868c46cbf18d613b972c889c75c1efb059edcd07399c33fff4d2e57569d29"),
    "libpthread.so.0": ("deb-libc6", "9944f6b3c862962dfe1dfffb364a0f4ed185562182695e1f31f1b20574d4dff6"),
    "libxkbcommon.so.0": ("deb-libxkbcommon0", "71751af41200831b41353c00daf04c320fbd40a070725030dba6c2d10593b7f2"),
}
# Keys in the Debian archive are always relative, never host paths.
PROGRAMS = {
    "discord": (upstream.DISCORD_SHA256, upstream.DISCORD_SIZE,
                upstream.DISCORD_PROGRAM, upstream.DISCORD_FILES["discord"]),
    "yandex": (upstream.YANDEX_SHA256, 216_719_572, "/opt/yandex/browser/yandex_browser", 307_981_736),
}


def runtime(cache, tool, destination, *, fetch=False):
    keys = {key for key, _ in RUNTIME.values()}
    if fetch:
        upstream.libraries(cache, keys)
    pins = EXTRA["packages"](keys)
    modules = {}
    for name, (key, digest) in RUNTIME.items():
        package = EXTRA["contents"](cache, pins[key])
        source = EXTRA["member"](package, name)
        data = EXTRA["convert"](tool, name, {"libc.so.6"}, source)
        if hashlib.sha256(data).hexdigest() != digest:
            raise ValueError("unreviewed system module")
        modules[name + ".orbimg"] = data
    destination.mkdir()
    for name, data in modules.items():
        with (destination / name).open("xb") as out:
            out.write(data)


def copy_member(package, entry, size, output):
    """Read just one regular program. Do not resolve or extract archive links."""
    found = False
    key = PurePosixPath(entry.removeprefix("/"))

    def visit(path, item, stream):
        nonlocal found
        if path != key:
            return
        if (found or not item.isreg() or item.size != size or not item.mode & 0o111
                or item.mode & 0o6000 or item.issparse()):
            raise ValueError("unexpected executable member")
        with stream.extractfile(item) as data:
            remaining = size
            while remaining:
                block = data.read(min(1 << 20, remaining))
                if not block:
                    raise ValueError("incomplete executable")
                output.write(block)
                remaining -= len(block)
            if data.read(1):
                raise ValueError("oversized executable")
        found = True

    deb.archive_members(package, visit)
    if not found:
        raise ValueError("no pinned executable")


def download(app, folder):
    digest, size, entry, length = PROGRAMS[app]
    url, hosts, package_name = upstream.OFFICIAL[app]
    path = folder / Path(entry).name
    with tempfile.TemporaryDirectory(dir=folder) as scratch:
        root = Path(scratch)
        if app == "yandex":
            index = root / "Packages.gz"
            upstream.download(url, hosts, index, upstream.INDEX)
            url, indexed_size, indexed_digest = upstream.yandex_entry(index)
            if (indexed_size, indexed_digest) != (size, digest):
                raise ValueError("unreviewed repository version")
        package = root / "package.deb"
        upstream.download(url, hosts, package, size)
        if package.stat().st_size != size or deb.digest(package) != digest:
            raise ValueError("package does not match the pinned release")
        if app == "discord":
            upstream.discord_release(package)
        else:
            info = deb.control(package)
            if (info.get("Package"), info.get("Architecture")) != (package_name, "amd64"):
                raise ValueError("different desktop package")
        with (root / "program").open("xb") as out:
            copy_member(package, entry, length, out)
        # Same filesystem. Never overwrite the destination or follow a symlink.
        path.hardlink_to(root / "program")
    return path


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profile", choices=("runtime", *PROGRAMS))
    parser.add_argument("out", type=Path)
    parser.add_argument("--cache", type=Path)
    parser.add_argument("--tool", type=Path)
    parser.add_argument("--fetch", action="store_true")
    args = parser.parse_args()
    if args.profile == "runtime":
        if not args.cache or not args.tool:
            parser.error("runtime requires --cache and --tool")
        runtime(args.cache, args.tool, args.out, fetch=args.fetch)
    else:
        if args.cache or args.tool or args.fetch:
            parser.error("supply only the release name and new output directory")
        args.out.mkdir()
        program = download(args.profile, args.out)
        print(program.name, program.stat().st_size, deb.digest(program))
