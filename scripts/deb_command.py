#!/usr/bin/env python3
"""Inspect local amd64 DEBs and optionally build one private ORBIMG v5.

Only for trusted vendor files. No downloading, installation, maintainer
scripts, ldd, guest commands or execution of any package member.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile

import source_layout
import steam_bootstrap


# Prefer the real executable over a desktop launcher or a symlink.
ENTRIES = {
    "yandex-browser-stable": "/opt/yandex/browser/yandex_browser",
    "discord": "/usr/share/discord/Discord",
    "steam-installer": "/usr/games/steam",
    "steam-launcher": "/usr/bin/steam",
}
LIBDIRS = ("usr/lib/x86_64-linux-gnu", "lib/x86_64-linux-gnu",
           "usr/lib64", "lib64", "usr/lib", "lib")
LINKER = "ld-linux-x86-64.so.2"
MAX_IMAGE = 512 << 20
MAX_DATA = 64 << 20
TOOLS_ENV = {"PATH": os.defpath, "LC_ALL": "C", "DEBUGINFOD_URLS": ""}


def regular(path):
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"expected a regular local file: {path}")
    return path.resolve(strict=True)


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def label(name):
    return bool(re.fullmatch(r"[a-zA-Z0-9_+][a-zA-Z0-9_+.-]{0,254}", name))


def command_name(name):
    return (label(name) and len(name) <= 248 and not name.endswith(".")
            and name.lower() not in {"v8-engine", "elf", "telegram"})


def relative(name):
    if (not name or len(name) > 512 or "\\" in name or "\x00" in name
            or any(x in ("", ".", "..") for x in name.split("/"))):
        raise ValueError(f"invalid relative name: {name!r}")
    return PurePosixPath(name)


def control(path):
    proc = subprocess.run(["dpkg-deb", "-f", path, "Package", "Version", "Architecture",
                           "Depends", "Pre-Depends"], env=TOOLS_ENV, capture_output=True,
                          timeout=30, check=True)
    info = {}
    for line in re.sub(rb"\n[ \t]+", b" ", proc.stdout).decode("utf-8").splitlines():
        key, sep, value = line.partition(": ")
        if not sep or key in info or not value or not value.isprintable():
            raise ValueError("invalid Debian metadata")
        info[key] = value
    if not label(info.get("Package", "")) or not info.get("Version"):
        raise ValueError("missing Debian package name or version")
    if info.get("Architecture") != "amd64":
        raise ValueError(f"{info['Package']}: expected amd64, got {info.get('Architecture')}")
    info["sha256"] = digest(path)
    return info


def archive_members(path, accept):
    # Never extract a tree. In particular, an archive link cannot become a
    # parent directory. Only explicitly selected regular files are copied.
    with subprocess.Popen(["dpkg-deb", "--fsys-tarfile", path], env=TOOLS_ENV,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as proc:
        with proc.stdout as reader:
            with tarfile.open(fileobj=reader, mode="r|") as stream:
                for n, item in enumerate(stream):
                    if n >= 100_000 or stream.offset > 2 << 30:
                        raise ValueError("excessive Debian data archive")
                    if item.isdir():
                        continue
                    key = relative(item.name.removeprefix("./"))
                    accept(key, item, stream)
            # dpkg-deb also writes tar block padding after the end record.
            while reader.read(65536):
                pass
        if proc.wait():
            raise ValueError("cannot read the Debian data archive")


class Selection:
    """Index SONAME links in memory. Host paths are generated independently."""

    def __init__(self, folder, entry, helpers, resources, dlopen=(), private=()):
        if (len(dlopen) > 512 or len(set(dlopen)) != len(dlopen)
                or any(not label(name) or name == LINKER or ".." in name or name.endswith(".")
                       or not (name.endswith(".so") or ".so." in name) for name in dlopen)):
            raise ValueError("invalid, duplicate or excessive dlopen SONAME")
        self.dlopen = tuple(dlopen)
        self.folder = folder
        self.entry = entry
        self.wanted = {entry: "program"}
        self.members = {}
        self.aliases = {}
        self.left = 2 * MAX_IMAGE
        self.data_left = MAX_DATA
        if not command_name(entry.name):
            raise ValueError("invalid or reserved program name")
        if len(helpers) > 16 or len(resources) > 4096 or len(private) + len(helpers) > 512:
            raise ValueError("excessive selection")
        for name in helpers:
            if (not command_name(name) or ".so" in name
                    or name.lower() == entry.name.lower()):
                raise ValueError("invalid helper name")
            self.request(relative(name), "helper")
        for name in resources:
            rel = relative(name)
            if (len(rel.parts) > 32 or len(f"/opt/{entry.name}/{name}") > 512
                    or rel.parts[0] in [entry.name, *helpers]
                    or any(not re.fullmatch(r"[a-zA-Z0-9 ._+,@-]{1,255}", x)
                           or x.endswith((" ", ".")) for x in rel.parts)):
                raise ValueError("invalid private resource path")
            self.request(rel, "data")
        for name in private:
            rel = relative(name)
            if (len(rel.parts) > 32 or len(f"/opt/{entry.name}/{name}") > 512
                    or rel.parts[0] in [entry.name, *helpers] or rel.name == LINKER
                    or not (rel.name.endswith(".so") or ".so." in rel.name)
                    or any(not label(x) or ".." in x or x.endswith(".") for x in rel.parts)):
                raise ValueError("invalid private library path")
            self.request(rel, "private")
        if private:
            ordered = sorted(self.wanted, key=lambda p: p.parts)
            if any(a in b.parents for a, b in zip(ordered, ordered[1:])):
                raise ValueError("selected file cannot be a directory")

    def request(self, rel, kind):
        key = self.entry.parent / rel
        if key in self.wanted:
            raise ValueError(f"duplicate request: {key}")
        self.wanted[key] = kind

    def accept(self, path, item, stream, *, primary):
        if not primary and self.wanted.get(path) == "private":
            return  # A library package may not provide a program's private module.
        kind = self.wanted.get(path) if primary else None
        library = (".so" in path.name and label(path.name) and path.name != LINKER
                   and (str(path.parent) in LIBDIRS or (primary and path.parent == self.entry.parent)))
        if not kind and not library:
            return
        if path in self.members or path in self.aliases:
            raise ValueError(f"ambiguous package file: {path}")
        if item.issym() and not kind:
            # Only same-directory SONAME aliases can be resolved. Neither
            # absolute targets nor path components are ever dereferenced.
            if not label(item.linkname) or ".so" not in item.linkname:
                raise ValueError(f"invalid library alias: {path}")
            self.aliases[path] = path.parent / item.linkname
            return
        if (not item.isfile() or item.issparse() or item.mode & 0o6000
                or (kind in ("program", "helper") and not item.mode & 0o100)
                or (kind == "data" and item.mode & 0o111)):
            raise ValueError(f"expected a regular unprivileged {kind or 'library'}: /{path}")
        if item.size < 0 or item.size > min(self.left, MAX_IMAGE):
            raise ValueError("excessive selected file size")
        if kind == "data":
            rel = path.relative_to(self.entry.parent)
            self.data_left -= item.size + 8 + len(f"/opt/{self.entry.name}/{rel}")
            if self.data_left < 0:
                raise ValueError("excessive data size")
        self.left -= item.size
        source = self.folder / str(len(self.members))
        with stream.extractfile(item) as data, source.open("xb") as dest:
            shutil.copyfileobj(data, dest)
        if source.stat().st_size != item.size:
            raise ValueError("incomplete Debian payload")
        self.members[path] = source

    def library(self, name):
        for directory in dict.fromkeys([self.entry.parent, *map(PurePosixPath, LIBDIRS)]):
            key = directory / name
            if key not in self.members and key not in self.aliases:
                continue
            seen = set()
            while key in self.aliases:
                if key in seen:
                    raise ValueError(f"cyclic library alias: {name}")
                seen.add(key)
                key = self.aliases[key]
            if self.wanted.get(key) == "private":
                continue  # No implicit /usr/lib alias for a path-selected object.
            return self.members.get(key)
        return None


def needed(path, key, *, role="library"):
    # The native importer independently walks PT_DYNAMIC and validates each
    # mapping. readelf is only for listing all unresolved SONAMEs in one pass.
    with path.open("rb") as stream:
        head = stream.read(20)
    if head.startswith(b"#!"):
        raise ValueError(f"{key}: shell/script launcher, no native application at this path")
    if (len(head) != 20 or head[:7] != b"\x7fELF\x02\x01\x01" or head[18:20] != b"\x3e\0"
            or head[16:18] not in ([b"\x02\0", b"\x03\0"] if role == "program" else [b"\x03\0"])):
        raise ValueError(f"{key}: expected x86-64 dynamic code")
    result = subprocess.run(["readelf", "-Wld", path], env=TOOLS_ENV, capture_output=True,
                            timeout=30, check=True)
    if role == "dlopen":
        # The Rust importer verifies the tag independently from PT_DYNAMIC.
        sonames = re.findall(rb"\(SONAME\)\s+Library soname: \[([^\]]+)\]", result.stdout)
        if sonames != [key.encode("ascii")] or result.stdout.count(b"(SONAME)") != 1:
            raise ValueError(f"{key}: missing or mismatched DT_SONAME")
    elif role == "private":
        if b"Requesting program interpreter:" in result.stdout or b" INTERP " in result.stdout:
            raise ValueError(f"{key}: private library requests an interpreter")
    elif role != "library":
        names = re.findall(rb"\[Requesting program interpreter: ([^\]]+)\]", result.stdout)
        if names != [b"/lib64/ld-linux-x86-64.so.2"]:
            raise ValueError(f"{key}: expected the x86-64 glibc interpreter")
    names = re.findall(rb"\(NEEDED\)\s+Shared library: \[([^\]]+)\]", result.stdout)
    if (result.stderr or len(names) != result.stdout.count(b"(NEEDED)")
            or b"Dynamic section at offset " not in result.stdout):
        raise ValueError(f"{key}: incomplete dynamic metadata")
    names = {name.decode("ascii") for name in names}
    if not all(label(name) and ".so" in name for name in names):
        raise ValueError(f"{key}: invalid dependency name")
    return names - {LINKER}


def closure(selection, report):
    # Explicit dlopen roots participate in the same bounded closure as the
    # executable, helpers and their transitive DT_NEEDED dependencies.
    pending = set(selection.dlopen)
    libraries = {}
    for key, role in selection.wanted.items():
        path = selection.members.get(key)
        if path is None:
            report["missing_files"].append("/" + str(key))
        elif role == "data":
            with path.open("rb") as stream:
                if stream.read(8).startswith((b"\x7fELF", b"ORBIMG", b"ORBEXEC", b"MZ", b"#!")):
                    raise ValueError(f"{key}: executable is not a resource")
        else:
            direct = needed(path, key, role=role)
            pending.update(direct)
            if role == "helper":
                helper = dict(dependencies=sorted(direct))
                layout = source_layout.summarize(path)
                if layout is not None:
                    helper["source_layout"] = layout
                    if os.environ.get("ORBITA_QA_SOURCE_READER") == "1":
                        from source_reader_probe import probe
                        helper["host_reader"] = probe(path, layout)
                report.setdefault("helper_programs", {})[key.name] = helper
            if role == "program":
                layout = source_layout.summarize(path)
                if layout is not None:
                    report["source_layout"] = dict(layout, dependencies=sorted(direct))
                    if os.environ.get("ORBITA_QA_SOURCE_READER") == "1":
                        from source_reader_probe import probe
                        report["host_reader"] = probe(path, layout)
    seen = set()
    available = 512 - sum(role in ("private", "helper") for role in selection.wanted.values())
    while pending:
        name = pending.pop()
        if name in seen:
            continue
        seen.add(name)
        if len(seen) > available:
            raise ValueError("excessive dependencies")
        source = selection.library(name)
        if source is None:
            report["missing_libraries"].append(name)
        else:
            role = "dlopen" if name in selection.dlopen else "library"
            pending.update(needed(source, name, role=role))
            libraries[name] = source
    report["missing_libraries"].sort()
    report["libraries"] = sorted(libraries)
    return libraries


def convert(selection, libraries, builder, output):
    if output.name != selection.entry.name + ".orbimg":
        raise ValueError(f"output filename must be {selection.entry.name}.orbimg")
    if output.exists() or output.is_symlink():
        raise ValueError("output already exists")
    root = selection.folder / "root"
    lib = root / LIBDIRS[0]
    lib.mkdir(parents=True)
    for name, source in libraries.items():
        os.link(source, lib / name)
    program = root / "opt" / selection.entry.name
    program.mkdir(parents=True)
    args = [part for name in selection.dlopen for part in ("--dlopen", name)]
    resources = []
    for key, role in selection.wanted.items():
        dest = program / key.relative_to(selection.entry.parent)
        dest.parent.mkdir(parents=True, exist_ok=True)
        # Do not mark the main input or any library executable on the host.
        # The importer requires owner execute permission only for helpers.
        source = selection.members[key]
        if role == "helper":
            source.chmod(0o700)
            args.extend(["--helper", "/" + dest.relative_to(root).as_posix()])
        elif role == "private":
            args.extend(["--private-library", "/" + dest.relative_to(root).as_posix()])
        elif role == "data":
            resources.append("/" + dest.relative_to(root).as_posix())
        source.rename(dest)
    if resources:
        args.extend(["--resources", *resources])
    staged = selection.folder / output.name
    builder = regular(builder)
    for cmd in (["import-linux", root, program / selection.entry.name, staged, *args],
                ["verify", staged]):
        result = subprocess.run([builder, *cmd], capture_output=True, timeout=300)
        if result.returncode:
            raise ValueError(f"{cmd[0]}: {result.stderr[:512].decode(errors='replace').strip()}")
    with staged.open("rb") as stream:
        if stream.read(8) != b"ORBIMG\x05\x01":
            raise ValueError("expected ORBIMG v5")
    result = {"file": str(output), "sha256": digest(staged), "bytes": staged.stat().st_size}
    # Temporary directory and destination share a filesystem. No overwrite
    # even on a race, and no partial result if conversion or verification fails.
    os.link(staged, output)
    return result


def run(args, report):
    package = regular(args.deb)
    info = report["package"] = control(package)
    entry = args.program or ENTRIES.get(info["Package"])
    if not entry or not entry.startswith("/"):
        raise ValueError("supply --program /path/to/unprivileged/binary")
    report["program"] = entry
    report["requested_helpers"] = args.helper
    report["requested_resources"] = args.resource
    report["requested_dlopen"] = list(getattr(args, "dlopen", ()))
    report["requested_private_libraries"] = list(getattr(args, "private_library", ()))
    if info["Package"] in steam_bootstrap.PINS and not args.program and not args.output:
        steam = steam_bootstrap.inspect(package, info, archive_members, digest)
        if steam is not None:
            report["steam"] = steam
            raise ValueError("shell/script launcher, no direct native client at this entry")
    work = args.output.parent if args.output else None
    with tempfile.TemporaryDirectory(dir=work) as folder:
        selection = Selection(Path(folder), relative(entry[1:]), args.helper, args.resource,
                              report["requested_dlopen"], report["requested_private_libraries"])
        for i, path in enumerate([package, *args.library_deb]):
            if i:
                path = regular(path)
                report["library_packages"].append(control(path))
            archive_members(path, lambda *record: selection.accept(*record, primary=i == 0))
        libraries = closure(selection, report)
        if report["missing_files"] or report["missing_libraries"]:
            raise ValueError("missing program, explicitly selected files or linked libraries")
        if args.output:
            report["output"] = convert(selection, libraries, args.builder, args.output)
            report["status"] = "verified_image"
        else:
            report["status"] = "inspected"


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("deb", type=Path)
    parser.add_argument("--program", help="absolute package path, never a host binary")
    parser.add_argument("--library-deb", type=Path, action="append", default=[])
    parser.add_argument("--helper", action="append", default=[], help="adjacent executable basename")
    parser.add_argument("--dlopen", action="append", default=[], metavar="SONAME",
                        help="additional private library and its linked dependencies (repeatable)")
    parser.add_argument("--private-library", action="append", default=[], metavar="PATH",
                        help="relative path to a module from the main package (repeatable)")
    parser.add_argument("--resource", action="append", default=[], help="relative adjacent file")
    parser.add_argument("--output", type=Path, help="new NAME.orbimg (default: inspect only)")
    parser.add_argument("--builder", type=Path, default=Path("target/release/orbita-build"))
    args = parser.parse_args(argv)
    report = {"status": "blocked", "launched": False, "library_packages": [],
              "missing_libraries": [], "missing_files": []}
    try:
        run(args, report)
    except (OSError, ValueError, tarfile.TarError, subprocess.SubprocessError) as e:
        report["reason"] = str(e)
    print(json.dumps(report, ensure_ascii=True, indent=2))
    return 1 if report["status"] == "blocked" else 0


if __name__ == "__main__":
    sys.exit(main())
