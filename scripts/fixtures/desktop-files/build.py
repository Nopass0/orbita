#!/usr/bin/env python3
"""Build x86-64 programs and a standalone 4 MiB FAT16 command disk.

Requires Clang, GNU ld, LLD, mtools and orbita-build. Never runs either
program on the host. --raw-pe places winhome.exe directly on the disk and
does not invoke the importer for Windows.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
MIB = 1024 * 1024


def package_disk(disk: Path, images: dict[str, bytes]) -> dict[str, str]:
    """Write and verify the command volume with reproducible FAT metadata."""
    # 2000-01-01 UTC is representable by FAT. Limit this test clock to
    # mtools and set the serial explicitly: mformat draws it separately.
    disk = disk.absolute()
    env = dict(os.environ, TZ="UTC0", SOURCE_DATE_EPOCH="946684800")

    def run(*command):
        subprocess.run(command, cwd=disk.parent, check=True, timeout=40, env=env)

    # mformat 4.0.43 with -C writes variable bytes in the unused last sector.
    # Create a zero-filled file ourselves and let mformat initialize only FAT.
    with disk.open("xb") as target:
        target.truncate(4 * MIB)
    run("mformat", "-i", disk, "-N", "0x20000101", "-T", "8192", "-c", "1", "::")
    run("mmd", "-i", disk, "::/pkg")
    checksums = {}
    for image, data in images.items():
        run("mcopy", "-i", disk, image, "::/pkg/")
        copied = subprocess.check_output(["mcopy", "-i", disk, f"::/pkg/{image}", "-"],
                                         timeout=10, env=env)
        if copied != data:
            raise ValueError(f"package round-trip failed for {image}")
        checksums[image] = hashlib.sha256(data).hexdigest()
    content = disk.read_bytes()
    if len(content) != 4 * MIB or content[54:62] != b"FAT16   ":
        raise ValueError("expected a 4 MiB FAT16 volume")
    return checksums


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--raw-pe", action="store_true",
                        help="deliver the original Win64 executable instead of a Windows ORBIMG")
    parser.add_argument("--timestamps", action="store_true",
                        help="check signed nanoseconds on Linux and 100 ns FILETIME on the same Win64 inode")
    parser.add_argument("--win-times", action="store_true",
                        help="also set and re-read Win64 times, requires --timestamps --raw-pe")
    parser.add_argument("--win-info", action="store_true",
                        help="compare Win64 handle information with Linux fstat, requires --win-times")
    parser.add_argument("--win-tree", action="store_true",
                        help="create and remove entries shared with both Linux commands, requires --win-info")
    parser.add_argument("--win-args", choices=("files", "narrow", "wide", "argv", "both", "tabs"),
                        help="test a Win64 command line import with --win-paths, or leave the PE unchanged with files")
    parser.add_argument("--win-find", nargs="?", const="utf8", choices=("utf8", "mixed"),
                        help="search the --win-paths disk, optionally switching A/W on each cursor")
    parser.add_argument("--win-module", action="store_true",
                        help="test both module name encodings before and after --win-paths changes directory")
    parser.add_argument("--win-paths", action="store_true",
                        help="share the UTF-8 working directory and a UTF-16 relative file on the original PE")
    parser.add_argument("--win-offsets", action="store_true",
                        help="check split seek and size results across 4 GiB on the original PE")
    parser.add_argument("--win-resize", action="store_true",
                        help="extend, inspect and truncate the Win64 output, requires --raw-pe")
    parser.add_argument("--allocate", action="store_true",
                        help="reserve, extend and trim the real desktop file before Win64 reads it")
    parser.add_argument("--stack-probe", action="store_true",
                        help="exercise separated user and kernel stack accesses on the guest")
    parser.add_argument("--builder", type=Path, default=Path("target/release/orbita-build"))
    parser.add_argument("--search", action="store_true",
                        help="build the Win64 directory search probe for --raw-pe")
    parser.add_argument("--move", action="store_true",
                        help="exercise same-volume Win64 file moves after --search")
    parser.add_argument("--clang", default="clang")
    parser.add_argument("--link", default="lld-link")
    args = parser.parse_args()
    if args.win_tree and not args.win_info:
        parser.error("--win-tree requires --win-info")
    if args.win_info and not args.win_times:
        parser.error("--win-info requires --win-times")
    if args.win_times and not (args.timestamps and args.raw_pe):
        parser.error("--win-times requires --timestamps and --raw-pe")
    if args.win_find and not args.win_paths:
        parser.error("--win-find requires --win-paths")
    if args.win_module and not args.win_paths:
        parser.error("--win-module requires --win-paths")
    if args.win_args and not args.win_paths:
        parser.error("--win-args requires --win-paths")
    if args.win_paths and (not args.raw_pe or args.search):
        parser.error("--win-paths requires --raw-pe without --search")
    if args.win_offsets and (not args.raw_pe or args.search):
        parser.error("--win-offsets requires --raw-pe without --search")
    if args.win_resize and (not args.raw_pe or args.search):
        parser.error("--win-resize requires --raw-pe without --search")
    if args.search and args.timestamps:
        parser.error("--timestamps uses the Win64 reader, --search selects a different program")
    if args.search and not args.raw_pe:
        parser.error("--search requires --raw-pe")
    if args.move and not args.search:
        parser.error("--move requires --search and --raw-pe")
    if args.out.exists():
        parser.error("use a new output directory")
    builder = args.builder.resolve(strict=True)
    with TemporaryDirectory(prefix="desktop-files-") as tmp:
        root = Path(tmp)

        def run(*command):
            subprocess.run(command, cwd=root, check=True, timeout=40)

        flags = ["-c", "-Oz", "-Wall", "-Wextra", "-Werror", "-ffreestanding",
                 "-fno-stack-protector", "-fno-asynchronous-unwind-tables"]
        if args.timestamps:
            flags.append("-DTIMESTAMP_PROBE")
        if args.stack_probe:
            flags.append("-DSTACK_PROBE")
        if args.win_tree:
            flags.append("-DWIN_TREE_PROBE")
        if args.win_paths:
            flags.append("-DWIN_PATH_PROBE")
        linux = ["linhome"]
        if args.win_info:
            linux.append("lincheck")
        for program in linux:
            extra = ["-DALLOCATION_PROBE"] if args.allocate and program == "linhome" else []
            if args.win_args == "tabs" and program == "linhome":
                extra.append("-DWIN_TAB_PROBE")
            run(args.clang, "--target=x86_64-linux-gnu", *flags, *extra, "-fno-pic", "-mstackrealign",
                HERE / f"{program}.c", "-o", f"{program}.o")
            run("ld", "-m", "elf_x86_64", "-static", "-z", "noexecstack", "-e", "_start",
                f"{program}.o", "-o", program)
        if args.win_info:
            flags.append("-DWIN_INFO_PROBE")
        if args.win_args and args.win_args != "files":
            route = {"narrow": 1, "wide": 2, "argv": 3, "both": 4, "tabs": 5}[args.win_args]
            flags.append(f"-DWIN_ARGUMENT_PROBE={route}")
        if args.win_find:
            flags.append("-DWIN_FIND_PROBE")
        if args.win_find == "mixed":
            flags.append("-DWIN_FIND_MIXED")
        if args.win_module:
            flags.append("-DWIN_MODULE_PROBE")
        if args.win_offsets:
            flags.append("-DWIN_OFFSET_PROBE")
        if args.win_resize:
            flags.append("-DWIN_RESIZE_PROBE")
        if args.win_times:
            flags.append("-DWIN_TIME_PROBE")
        if args.move:
            flags.append("-DMOVE_PROBE")
        run(args.clang, "--target=x86_64-pc-windows-msvc", *flags,
            HERE / ("findhome.c" if args.search else "winhome.c"), "-o", "winhome.obj")
        run(args.link, "/lib", "/machine:x64", f"/def:{HERE / 'kernel32.def'}",
            "/out:kernel32.lib")
        libraries = ["kernel32.lib"]
        if args.win_args in ("argv", "tabs"):
            run(args.link, "/lib", "/machine:x64", f"/def:{HERE / 'shell32.def'}",
                "/out:shell32.lib")
            libraries.append("shell32.lib")
        run(args.link, "/machine:x64", "/nodefaultlib", "/subsystem:console", "/Brepro",
            "/entry:mainCRTStartup", "/out:winhome.exe", "winhome.obj", *libraries)

        disk = root / ("desktop-pe.img" if args.raw_pe else "desktop-v2.img")
        images = {}
        programs = [(name, 1) for name in linux] + [("winhome.exe", 3)]
        for program, platform in programs:
            if args.raw_pe and platform == 3:
                image = program
                data = (root / image).read_bytes()
                if not data.startswith(b"MZ"):
                    raise ValueError("expected original Win64 executable")
            else:
                image = Path(program).stem + ".orbimg"
                run(builder, "import", program, image)
                run(builder, "verify", image)
                data = (root / image).read_bytes()
                if data[:12] != b"ORBIMG\x02\x01" + platform.to_bytes(4, "little"):
                    raise ValueError(f"unexpected platform or format for {image}")
            images[image] = data
        checksums = package_disk(disk, images)
        args.out.mkdir(parents=True)
        for name in dict.fromkeys([*checksums, "winhome.exe", disk.name]):
            with (args.out / name).open("xb") as output:
                output.write((root / name).read_bytes())
        (args.out / "sha256.json").write_text(json.dumps(checksums, indent=2) + "\n")
        print(f"verified {args.out / disk.name}")


if __name__ == "__main__":
    main()
