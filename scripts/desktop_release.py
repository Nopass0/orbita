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
import desktop_tool as private
import discord_client_release as bundle
import upstream_apps as upstream


EXTRA = runpy.run_path(str(Path(__file__).with_name("build-source-desktop-extra.py")))
RUNTIME = {
    "libgcc_s.so.1": ("deb-libgcc-s1", "c20868c46cbf18d613b972c889c75c1efb059edcd07399c33fff4d2e57569d29"),
    "libpthread.so.0": ("deb-libc6", "9944f6b3c862962dfe1dfffb364a0f4ed185562182695e1f31f1b20574d4dff6"),
    "libxkbcommon.so.0": ("deb-libxkbcommon0", "71751af41200831b41353c00daf04c320fbd40a070725030dba6c2d10593b7f2"),
}
# Archive keys are always relative, never host paths.
PROGRAMS = {
    bundle.PROFILE: (bundle.SHA256, bundle.PACKED, bundle.NAME, bundle.PROGRAM[0]),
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


# Selected *data* from the same reviewed packages, not a second executable.
# The USB test uses one 100% display. Leave out the optional 200% assets.
DATA = {
    bundle.PROFILE: {name: pin[0] for name, pin in bundle.ASSETS.items()},
    "discord": {"launcher.conf": 60},
    "yandex": {
        "browser_100_percent.pak": 6_941_041,
        "icudtl.dat": 10_842_704,
        "locales/en-US.pak": 750_453,
        "locales/ru.pak": 1_515_360,
        "resources.pak": 26_120_842,
        "v8_context_snapshot.bin": 754_232,
    },
}


def _transfer(stream, item, size, output):
    with stream.extractfile(item) as data:
        remaining = size
        while remaining:
            block = data.read(min(1 << 20, remaining))
            if not block or len(block) > remaining:
                raise ValueError("incomplete release member")
            output.write(block)
            remaining -= len(block)
        if data.read(1):
            raise ValueError("oversized release member")


def copy_member(package, entry, size, output, *, data=None, directory=None, pair=None, widget=False,
                members=None, origin=False, addon=False, reporter=False):
    """Stream one executable and an optional fixed manifest without extracting archive paths."""
    key = PurePosixPath(entry.removeprefix("/"))
    pending = {key: size}
    if pair:
        if pair.owner != key.name or pair.parent_pin[0] != size:
            raise ValueError("unexpected parent program")
        pending[key.with_name(pair.name)] = pair.tool_pin[0]
    module = key.parent / "widgets/common.so" if widget else None
    if reporter and not addon:
        raise ValueError("reporter requires the complete private client")
    if addon and not origin:
        raise ValueError("addon requires the private client")
    if origin:
        reader = bundle.reporter_members if reporter else bundle.addon_members if addon else bundle.origin_members
        if (pair or widget or key != PurePosixPath(bundle.NAME) or members is not reader
                or not data or directory is None or size != bundle.PROGRAM[0]):
            raise ValueError("private library requires the pinned desktop client")
        module = key.with_name(bundle.LIBRARY)
        pending[module] = bundle.LIBRARY_PIN[0]
        if addon:
            pending[key.with_name(bundle.ADDON)] = bundle.ADDON_PIN[0]
        if reporter:
            pending[key.with_name(bundle.REPORTER)] = bundle.REPORTER_PIN[0]
    if widget:
        if pair != private.BROWSER:
            raise ValueError("browser module requires both verified executables")
        pending[module] = private.WIDGET_PIN[0]
    # Paths come from the compiled-in inventory only. A flat temporary
    # filename also avoids traversal and user-supplied ancestor directories.
    expected = {key.parent / name: (i, length)
                for i, (name, length) in enumerate((data or {}).items())}
    seen = set()

    def visit(path, item, stream):
        if ((addon and path == key.with_name(bundle.ADDON))
                or (reporter and path == key.with_name(bundle.REPORTER))):
            length = pending.pop(path, None)
            if (length is None or item.size != length or not item.isreg() or item.issparse()
                    or item.mode & 0o7000 or not item.mode & 0o111 or not item.mode & 0o400):
                raise ValueError("unexpected native sibling")
            # Preserve the exact source bytes. Archive mode never grants exec.
            name = bundle.ADDON if path.name == bundle.ADDON else bundle.REPORTER
            with (directory / name).open("xb") as dest:
                _transfer(stream, item, length, dest)
            return
        if path == module:
            length = pending.pop(path, None)
            invalid = (item.mode & 0o7111 or not item.mode & 0o400) if origin else item.mode != 0o644
            if length is None or item.size != length or not item.isreg() or item.issparse() or invalid:
                raise ValueError("unexpected private library member")
            staged = directory / (bundle.LIBRARY if origin else private.WIDGET)
            with staged.open("xb") as dest:
                _transfer(stream, item, length, dest)
            if not origin and deb.digest(staged) != private.WIDGET_PIN[1]:
                raise ValueError("changed browser library")
            return
        if path in expected:
            i, length = expected[path]
            if (path in seen or not item.isreg() or item.issparse() or item.mode & 0o6111
                    or item.size != length or not 0 < length <= 32 << 20):
                raise ValueError("unexpected data member")
            with (directory / f"data-{i}").open("xb") as dest:
                _transfer(stream, item, length, dest)
            seen.add(path)
            return
        if path != key and not (pair and path == key.with_name(pair.name)):
            return
        length = pending.pop(path, None)
        if (length is None or not item.isreg() or item.size != length or not item.mode & 0o111
                or item.mode & 0o6000 or item.issparse()):
            raise ValueError("unexpected executable member")
        if path == key:
            _transfer(stream, item, length, output)
        else:
            with (directory / pair.name).open("xb") as dest:
                _transfer(stream, item, length, dest)

    (members or deb.archive_members)(package, visit)
    if seen != expected.keys():
        raise ValueError("missing data member")
    if pending:
        raise ValueError("no pinned executable")


def write_pages(program, pin, table, table_pin):
    """Verify actual bytes, including the short last page, before publishing the pair."""
    with program.open("rb") as source, table.open("xb") as output:
        report = upstream.program_pages(source, source.read(20), pin[0], output)
    if (report["sha256"] != pin[1]
            or (report["pages"] * 32, report["page_table_sha256"]) != table_pin):
        raise ValueError("unreviewed executable or page table")


def publish_pair(pair, root, folder):
    """Keep tables in the build directory, separate from the USB executable tree."""
    program = root / "program"
    if pair.owner_table:
        name, pin = pair.owner_table
        write_pages(program, pair.parent_pin, root / name, pin)
    elif (program.stat().st_size, deb.digest(program)) != pair.parent_pin:
        raise ValueError("unexpected parent program")
    write_pages(root / pair.name, pair.tool_pin, root / pair.pages, pair.table_pin)
    binaries = folder / (pair.owner + ".tools")
    binaries.mkdir()
    (binaries / pair.name).hardlink_to(root / pair.name)
    (folder / pair.pages).hardlink_to(root / pair.pages)
    if pair.owner_table:
        (folder / name).hardlink_to(root / name)


def tools_for(app, program):
    """Accept the fixed pair from a private staging directory, never a wildcard."""
    if program.name != PurePosixPath(PROGRAMS[app][2]).name:
        raise ValueError("unexpected parent program")
    pair = private.for_owner(program.name)
    directory = program.parent / (pair.owner + ".tools")
    child = directory / pair.name
    if (directory.is_symlink() or not directory.is_dir() or child.is_symlink()
            or not child.is_file() or child.stat().st_size != pair.tool_pin[0]):
        raise ValueError("unexpected private executable")
    return [(pair.owner, pair.name, child)]


def _download_deb(app, root, size, digest):
    url, hosts, package_name = upstream.OFFICIAL[app]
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
    return package


def download(app, folder, *, resources=False, tools=False, crashpad=False, widget=False, origin=False, addon=False, reporter=False):
    if reporter and not addon:
        raise ValueError("reporter requires the complete private client")
    if addon and not origin:
        raise ValueError("addon requires the standalone client and private library")
    if origin and (app != bundle.PROFILE or not resources or tools or crashpad or widget):
        raise ValueError("private origin requires the standalone desktop client and its data")
    if widget and not crashpad:
        raise ValueError("browser module requires the reviewed browser with crash handler")
    if tools and (app != private.PARENT or not resources):
        raise ValueError("private executable requires the reviewed Discord launch with data")
    if crashpad and (app != "yandex" or not resources):
        raise ValueError("crash handler requires the reviewed browser with data")
    digest, size, entry, length = PROGRAMS[app]
    path = folder / Path(entry).name
    with tempfile.TemporaryDirectory(dir=folder) as scratch:
        root = Path(scratch)
        distro = app == bundle.PROFILE
        package = bundle.fetch(root) if distro else _download_deb(app, root, size, digest)
        manifest = resource_sizes(app, origin=origin) if resources else {}
        pair = private.for_owner(path.name) if tools or crashpad else None
        members = bundle.origin_members if origin else bundle.members if distro else None
        if addon:
            members = bundle.reporter_members if reporter else bundle.addon_members
        with (root / "program").open("xb") as out:
            copy_member(package, entry, length, out, data=manifest, directory=root, pair=pair,
                        widget=widget, members=members, origin=origin, addon=addon, reporter=reporter)
        if distro:
            bundle.verify(root, manifest, origin=origin, addon=addon, reporter=reporter)
        if origin:
            bundle.publish(root, folder, addon=addon, reporter=reporter)
        if pair:
            publish_pair(pair, root, folder)
            if widget:
                target = folder / (pair.owner + ".tools") / private.WIDGET
                target.hardlink_to(root / private.WIDGET)
        # The optional target is a fresh directory in this test's temporary
        # root. A failed or partial copy must never produce an executable.
        if manifest:
            data_dir = folder / (path.name + ".files")
            data_dir.mkdir()
            for i, name in enumerate(manifest):
                (data_dir / staged_name(i, name, origin)).hardlink_to(root / f"data-{i}")
        path.hardlink_to(root / "program")
    return path


def staged_name(index, name, origin):
    """A stable, flat host slot also used by the ABI test, independent of archive order."""
    return "client-archive" if origin and name == bundle.ARCHIVE else f"data-{index}"


def resource_sizes(app, *, origin=False):
    if not origin:
        return DATA[app]
    if app != bundle.PROFILE:
        raise ValueError("private data requires the reviewed standalone desktop client")
    return {name: pin[0] for name, pin in bundle.assets(origin=True).items()}


def resources_for(app, program, *, origin=False):
    """Recreate the fixed associations. Never enumerate a local program directory."""
    if program.name != PurePosixPath(PROGRAMS[app][2]).name:
        raise ValueError("application identity changed")
    directory = program.parent / (program.name + ".files")
    items = []
    for i, (name, length) in enumerate(resource_sizes(app, origin=origin).items()):
        source = directory / staged_name(i, name, origin)
        if (directory.is_symlink() or source.is_symlink() or not source.is_file()
                or source.stat().st_size != length):
            raise ValueError("unexpected data file")
        items.append((program.name, name, source))
    return items


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profile", choices=("runtime", *PROGRAMS))
    parser.add_argument("out", type=Path)
    parser.add_argument("--cache", type=Path)
    parser.add_argument("--tool", type=Path)
    parser.add_argument("--fetch", action="store_true")
    parser.add_argument("--with-widget", action="store_true",
                        help="include the unmodified browser library with --with-crashpad")
    options = parser.add_mutually_exclusive_group()
    options.add_argument("--with-crashpad", action="store_true",
                         help="include the reviewed Yandex data, crash handler and both build-only tables")
    options.add_argument("--with-origin", action="store_true",
                         help="include the original Discord desktop library, data and two build-only tables")
    options.add_argument("--with-origin-addon", action="store_true",
                         help="include --with-origin and the verified sibling updater.node library")
    options.add_argument("--with-origin-reporter", action="store_true",
                         help="include --with-origin-addon and its independent original reporting child")
    options.add_argument("--with-updater", action="store_true",
                        help="include the reviewed Discord launcher data, executable and build-only digests")
    args = parser.parse_args()
    addon = args.with_origin_addon or args.with_origin_reporter
    origin = args.with_origin or addon
    if origin and args.profile != bundle.PROFILE:
        parser.error("--with-origin requires the reviewed standalone desktop client")
    if args.with_widget and not args.with_crashpad:
        parser.error("--with-widget requires --with-crashpad")
    if args.with_crashpad and args.profile != "yandex":
        parser.error("--with-crashpad is restricted to the reviewed Yandex release")
    if args.with_updater and args.profile != private.PARENT:
        parser.error("--with-updater is restricted to the reviewed Discord release")
    if args.profile == "runtime":
        if not args.cache or not args.tool:
            parser.error("runtime requires --cache and --tool")
        runtime(args.cache, args.tool, args.out, fetch=args.fetch)
    else:
        if args.cache or args.tool or args.fetch:
            parser.error("supply only the release name and new output directory")
        args.out.mkdir()
        program = download(args.profile, args.out, resources=args.with_updater or args.with_crashpad or origin,
                           tools=args.with_updater, crashpad=args.with_crashpad, widget=args.with_widget,
                           origin=origin, addon=addon, reporter=args.with_origin_reporter)
        print(program.name, program.stat().st_size, deb.digest(program))
