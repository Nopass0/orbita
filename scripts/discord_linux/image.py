"""Append the complete pinned distribution to the reference Linux RAM image."""
import gzip
import hashlib
import io
from pathlib import PurePosixPath
import shutil
import stat
import tempfile

import discord_client as client
import discord_client_release as release
import upstream_apps
from . import core


# The same archive as discord-client.yml, including the original Linux
# sandbox helper. No vendor filename is used as a path on the runner.
INVENTORY = dict(regular=77, bytes=281077469, links=0, directories=0)
PINS = {
    release.NAME: release.PROGRAM, release.LIBRARY: release.LIBRARY_PIN,
    release.ADDON: release.ADDON_PIN, **release.assets(origin=True),
    "chrome_200_percent.pak": (1269057, "1641a246c6ecb375bb5cc37211a56806041f8a4eb67f0323bbfbf96b222f540d"),
    "chrome-sandbox": (15232, "536488054c08db6e601b68eb9cd38699757869f9ab38000f9672ed873f3df661"),
    "chrome_crashpad_handler": (1918544, "9eaddcc00541578e009cd3216b3ece823b6694a560035184e3095e1321df4656"),
    "updater_launcher": (392664, "0b5fd709141242ea4c8ea94a5cc43a925d090c6df59b44222a5b16e168056967"),
    "libEGL.so": (260592, "c714bbdb786c0c0dfea71765ed95bdb5bf36b95efd157f1f49bb7abea42aa2c2"),
    "libGLESv2.so": (5836168, "9115584b2f217c498bc54fb134e0bbb4c7ea548b2293fe4696084396eec16257"),
    "libvk_swiftshader.so": (4657528, "0fadccecb1db77d2d004953dc71aede4b52546e46f97ea67f16f2cf878b37f26"),
    "libvulkan.so.1": (651128, "a03f197c09b9799fda931da38db93a98a77fd553803b418289e4f1811bd599f9"),
}
EXECUTABLES = {release.NAME, release.ADDON, "chrome-sandbox", "chrome_crashpad_handler", "updater_launcher"}
TABLES = {
    release.NAME: release.PAGE_TABLE_SHA256, release.LIBRARY: release.LIBRARY_TABLE_SHA256,
    release.ADDON: release.ADDON_TABLE_SHA256,
}


def validated(raw):
    members = {}

    def register(key, item, _archive):
        if not key.as_posix().isascii() or not key.as_posix().isprintable():
            raise ValueError("invalid member")
        members[key] = (item.offset_data, item.size, bool(item.mode & 0o111))

    if client.archive_members(raw, register) != INVENTORY:
        raise ValueError("different inventory")
    (root,) = [name.parent for name in members if name.name == release.NAME]
    # Discord 1.0.177 stores the distribution index beside files/.
    # It is part of the pinned archive, never part of the installed tree.
    if root == PurePosixPath("files"):
        members.pop(PurePosixPath("delta_manifest.json"), None)
    files = {name.relative_to(root).as_posix(): m for name, m in members.items()}
    if (not PINS.keys() <= files.keys() or not files[release.NAME][2]
            or not files["chrome-sandbox"][2]
            or any(parent.as_posix() in files for name in files for parent in PurePosixPath(name).parents)):
        raise ValueError("inconsistent client directory")
    for name, (size, digest) in PINS.items():
        offset, length, _ = files[name]
        if length != size:
            raise ValueError("incorrect size")
        raw.seek(offset)
        data = raw.read(size)
        if len(data) != size or hashlib.sha256(data).hexdigest() != digest:
            raise ValueError("incorrect member")
        if name in TABLES:
            stream = io.BytesIO(data)
            pages = upstream_apps.program_pages(stream, stream.read(20), size)
            if pages["page_table_sha256"] != TABLES[name]:
                raise ValueError("incorrect table")
    return files


MODULE_ROOTS = {
    "node": PurePosixPath("resources/node_modules"),
    "bundled": PurePosixPath("resources/modules"),
}


def selected(files, layout):
    if layout in ("full", "core", *MODULE_ROOTS):
        return files
    if layout not in ("files", "files_crashpad"):
        raise ValueError("unsupported file comparison")
    # Match the origin-plus-addon trial, preserving the official Linux
    # sandbox helper in both boots. Only the crash reporter differs.
    allowed = {release.NAME, release.LIBRARY, release.ADDON, "chrome-sandbox",
               *release.assets(origin=True)}
    if layout == "files_crashpad":
        allowed.add("chrome_crashpad_handler")
    if not allowed <= files.keys():
        raise ValueError("missing comparison member")
    return {k: v for k, v in files.items() if k in allowed}


class _Seed:
    """One verified module archive per run, shared only between its two layouts."""
    def __init__(self, work):
        self.work = work
        self._files = None

    def files(self):
        if self._files is None:
            self._files = core.fetch(self.work)
        return self._files


def append(raw, output, layout="full", *, work=None, seed=None):
    # Construct a newc stream directly. Only the disposable guest kernel
    # interprets these modes. The original, separately pinned sandbox
    # helper has its normal root-owned installation mode inside Linux.
    files = selected(validated(raw), layout)
    module_root = MODULE_ROOTS.get(layout)
    if module_root is not None and any(PurePosixPath(name).is_relative_to(module_root)
                                       or PurePosixPath(name) in module_root.parents for name in files):
        raise ValueError("existing module resource path")
    prefix = PurePosixPath("opt/Discord")
    directories = set()
    serial = 0

    def record(path, mode, size=0, source=raw, uid=0):
        nonlocal serial
        name = str(path).encode("ascii") + b"\0"
        serial += 1
        fields = (serial, mode, uid, uid, 1, 0, size, 0, 0, 0, 0, len(name), 0)
        header = b"070701" + "".join(f"{n:08x}" for n in fields).encode("ascii") + name
        output.write(header + bytes(-len(header) % 4))
        remaining = size
        while remaining:
            chunk = source.read(min(remaining, 1 << 20))
            if not chunk:
                raise ValueError("short member")
            output.write(chunk)
            remaining -= len(chunk)
        output.write(bytes(-size % 4))

    for name, (offset, size, executable) in files.items():
        path = prefix / name
        for parent in reversed(path.parents):
            if parent.is_relative_to(prefix) and parent not in directories:
                record(parent, stat.S_IFDIR | 0o755)
                directories.add(parent)
        raw.seek(offset)
        mode = 0o4755 if name == "chrome-sandbox" else 0o555 if executable and name in EXECUTABLES else 0o444
        record(path, stat.S_IFREG | mode, size)
    if layout == "core" or module_root is not None:
        # The temporary Linux user owns this single installed module.
        # No vendor bytes or profile entries are materialized on the host.
        modules = (seed if seed is not None else _Seed(work)).files()
        for name, data in modules.items():
            path = core.DIRECTORY / name
            for parent in reversed(path.parents):
                if len(parent.parts) > 1 and parent not in directories:
                    record(parent, stat.S_IFDIR | 0o700, uid=1000)
                    directories.add(parent)
            record(path, stat.S_IFREG | 0o600, len(data), io.BytesIO(data), 1000)
        if module_root is not None:
            # Keep the ordinary profile and its index identical. Add only
            # the reviewed package, not installed.json or an executable.
            for name, data in modules.items():
                if name == "installed.json":
                    continue
                relative = PurePosixPath(name)
                if relative.parts[:1] != (core.MODULE,) or ".." in relative.parts:
                    raise ValueError("unexpected resource member")
                path = prefix / module_root / relative
                for parent in reversed(path.parents):
                    if parent.is_relative_to(prefix) and parent not in directories:
                        record(parent, stat.S_IFDIR | 0o755)
                        directories.add(parent)
                record(path, stat.S_IFREG | 0o444, len(data), io.BytesIO(data))
    record("TRAILER!!!", 0)


def prepare(work, base, layouts):
    source = release.fetch(work)
    seed = _Seed(work)
    images = {}
    with tempfile.TemporaryFile(dir=work) as raw:
        if client.unpack(source, raw) != 281136128:
            raise ValueError("unexpected unpacked size")
        for layout in dict.fromkeys(layouts):
            path = work / f"guest-{len(images)}.gz"
            raw.seek(0)
            with path.open("xb") as out:
                with (base / "base.gz").open("rb") as linux:
                    shutil.copyfileobj(linux, out)
                with gzip.GzipFile(mode="wb", fileobj=out, compresslevel=1, mtime=0) as vendor:
                    append(raw, vendor, layout, seed=seed)
            images[layout] = path
    return images
