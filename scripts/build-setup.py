#!/usr/bin/env python3
"""Build x86_64 Orbita Setup, its read-only demo and installed system.

Writes ordinary files under target/ and dist/. This tool has no disk selector.
The UEFI loader verifies both payloads against the digests embedded at build time.
"""
import argparse
import hashlib
import os
import runpy
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
from zipfile import ZIP_DEFLATED, ZipFile

try:
    import check_firmware_sources as firmware
except ModuleNotFoundError:
    from scripts import check_firmware_sources as firmware


ROOT = Path(__file__).resolve().parents[1]
check_v8 = runpy.run_path(str(ROOT / "scripts/check_v8_native.py"))["verify"]
select_v8 = runpy.run_path(str(ROOT / "scripts/native_v8.py"))["select"]
TARGET = "x86_64-orbita-uefi"
IMAGE = "Orbita-Setup-x86_64.img"
DIST = "Orbita-Setup"
FIRMWARE = ("BOOTX64.EFI", "DEMO.EFI", "SYSTEM.EFI")


def command(*args, env=None):
    subprocess.run(list(map(str, args)), cwd=ROOT, env=env, check=True)


def build(cache, trace=False, test_kit=False, v8_native=None, commands=None):
    """Keep each profile's bytes before Cargo updates the shared output."""
    if commands is not None and (commands.is_symlink() or not commands.is_dir()):
        raise ValueError("--commands needs a local directory")
    selection = ["--v8-browser", select_v8(v8_native)]
    if commands is not None:
        selection.extend(["--commands", commands.resolve()])
    command("cargo", "run", "--locked", "-p", "orbita-build", "--", "pack-all", *selection)
    disk = "orbita-v8-browser-pkg.img"
    if commands is not None:
        disk = "orbita-commands-pkg.img"
    env = dict(os.environ, ORBITA_LIVE_PACKAGES=str(ROOT / "target" / disk))
    efi = cache / TARGET / "release"
    cache.mkdir(parents=True, exist_ok=True)
    for mode, name, var in [
        ("live-usb-ram-only", "DEMO.EFI", "ORBITA_SETUP_DEMO"),
        ("installed", "SYSTEM.EFI", "ORBITA_SETUP_SYSTEM"),
    ]:
        features = mode + (",test-kit" if test_kit else "") + ",v8-browser"
        command("cargo", "kernel", "--locked", "--no-default-features", "--features", features, "--target-dir", cache, env=env)
        # Atomic replacement also keeps a stale local symlink out of the copy path.
        with TemporaryDirectory(dir=cache) as tmp:
            saved = Path(tmp) / name
            shutil.copyfile(efi / "orbita-kernel.efi", saved)
            check_v8(saved)
            saved.replace(cache / name)
        env[var] = str(cache / name)
    command("cargo", "build", "--release", "--locked", "-p", "orbita-setup",
            "--features", "wizard,trace" if trace else "wizard", "--target", f"targets/{TARGET}.json",
            "--target-dir", cache, "-Z", "json-target-spec",
            "-Z", "build-std=core,alloc,compiler_builtins",
            "-Z", "build-std-features=compiler-builtins-mem", env=env)
    command("cargo", "build", "--release", "--locked", "-p", "orbita-setup", "--target-dir", cache)
    host = "orbita-setup.exe" if os.name == "nt" else "orbita-setup"
    return (cache / "release" / host, efi / "orbita-setup.efi", cache / "DEMO.EFI", cache / "SYSTEM.EFI")


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for data in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(data)
    return digest.hexdigest()


def publish(builder, loader, demo, installed, folder, *, test_kit=False):
    """Only publish a complete, read-back checked kit. Never include old output."""
    if ROOT not in folder.resolve().parents or folder.is_symlink() or folder.parent.is_symlink():
        raise ValueError("setup output must be a local project directory")
    folder.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=folder) as temporary:
        work = Path(temporary)
        for source, name in zip((loader, demo, installed), FIRMWARE):
            if not source.is_file() or source.is_symlink():
                raise ValueError(f"not a regular setup payload: {source}")
            shutil.copyfile(source, work / name)
            firmware.verify(work / name)
        # The Rust builder checks the loader's manifest, creates a *new*
        # file, then reads the files and partition structures back.
        command(builder, "image", *(work / name for name in FIRMWARE), work / IMAGE)
        for name in ("Orbita-Setup-USB.ps1", "Orbita-UsbTarget.ps1"):
            shutil.copyfile(ROOT / "scripts" / name, work / name)
        shutil.copyfile(ROOT / "docs/setup.md", work / "setup.md")
        if test_kit:
            shutil.copyfile(ROOT / "assets/test-kit/Старт.md", work / "Start.md")
        files = sorted(work.iterdir())
        manifest = work / "SHA256SUMS"
        manifest.write_bytes("".join(f"{sha256(p)}  {p.name}\n" for p in files).encode("ascii"))
        files.append(manifest)
        archive = work / (DIST + ("-Test" if test_kit else "") + ".zip")
        with ZipFile(archive, "x", compression=ZIP_DEFLATED, compresslevel=3) as bundle:
            for path in files:
                bundle.write(path, path.name)
        # Publish the digest list last, so mixed versions fail validation.
        for path in files:
            path.replace(folder / path.name)
        archive.replace(folder.parent / archive.name)
    print(f"Setup ready at {folder}. No physical disk was selected or changed.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--trace", action="store_true",
                        help="write a separate QEMU test kit with serial page and progress markers")
    parser.add_argument("--test-kit", action="store_true",
                        help="include desktop guide, test apps and hardware diagnostics in both systems")
    parser.add_argument("--v8-native", type=Path, metavar="WORKER.orbimg",
                        help="reuse a trusted local V8 worker for both demo and installed systems")
    parser.add_argument("--commands", type=Path, metavar="DIR",
                        help="include local ORBIMG v2 and v5 commands in both systems")
    args = parser.parse_args()
    if args.commands is not None:
        args.commands = args.commands.absolute()
    if args.v8_native is not None:
        args.v8_native = args.v8_native.absolute()
    os.chdir(ROOT)
    output = ROOT / "target/setup-proof" if args.trace else ROOT / "dist"
    name = DIST + ("-Test" if args.test_kit else "")
    cache = "setup-test-build" if args.test_kit else "setup-build"
    try:
        files = build(ROOT / "target" / cache, args.trace, args.test_kit, args.v8_native, args.commands)
    except ValueError as exc:
        parser.error(str(exc))
    publish(*files, output / name, test_kit=args.test_kit)


if __name__ == "__main__":
    main()
