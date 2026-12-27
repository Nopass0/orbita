"""Build an isolated live USB distribution without accessing any block device."""
from pathlib import Path
import argparse
import hashlib
import os
import runpy
import shutil
import subprocess
import tempfile
from zipfile import ZipFile, ZIP_DEFLATED

ROOT = Path(__file__).resolve().parents[1]
check_v8 = runpy.run_path(str(ROOT / "scripts/check_v8_native.py"))["verify"]
live = runpy.run_path(str(ROOT / "scripts/make-live-usb.py"))


def publish(efi, folder, profile_mib=live["DEFAULT_PROFILE_MIB"], *, test_kit=False, telegram=None):
    loader = efi.read_bytes()
    live["verify_loader"](loader)
    folder.mkdir(parents=True, exist_ok=True)
    if folder.is_symlink() or ROOT not in folder.resolve().parents:
        raise ValueError("live output must stay within the working tree")
    with tempfile.TemporaryDirectory(dir=folder) as tmp:
        temp = Path(tmp)
        if telegram is None:
            (temp / "BOOTX64.EFI").write_bytes(loader)
            (temp / "BOOTX64.sha256").write_text(hashlib.sha256(loader).hexdigest(), encoding="ascii")
        with (temp / "Orbita-Live-x86_64.img").open("xb") as image:
            live["write_image"](image, loader, profile_mib, telegram=telegram)
        # The file-copy utility only writes the standalone EFI. Distribute
        # this optional profile as an image with its complete FAT layout.
        if telegram is None:
            for script in ("Orbita-USB.ps1", "Orbita-UsbTarget.ps1"):
                shutil.copyfile(ROOT / "scripts" / script, temp / script)
        shutil.copyfile(ROOT / "docs/live-usb.md", temp / "live-usb.md")
        with (temp / "Orbita-Live-x86_64.img").open("rb") as image:
            digest = hashlib.file_digest(image, "sha256").hexdigest()
        (temp / "SHA256SUMS").write_text(f"{digest}  Orbita-Live-x86_64.img\n", encoding="ascii", newline="\n")
        # Never include files left by another build or supplied by the user.
        if test_kit:
            shutil.copyfile(ROOT / "assets/test-kit/Старт.md", temp / "Start.md")
        files = sorted(temp.iterdir())
        suffix = ("-Test" if test_kit else "") + ("-Telegram" if telegram is not None else "")
        archive = temp / f"Orbita-Live-USB{suffix}.zip"
        with ZipFile(archive, "x", compression=ZIP_DEFLATED, compresslevel=3) as bundle:
            for f in files:
                bundle.write(f, f.name)
        for f in files:
            f.replace(folder / f.name)
        archive.replace(folder.resolve().parent / archive.name)
    print(f"Live files ready in {folder}. No physical drive was modified.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile-mib", type=int, default=live["DEFAULT_PROFILE_MIB"],
                        help="total ORBITA.DAT size in the image (4–1024 MiB)")
    parser.add_argument("--test-kit", action="store_true",
                        help="include desktop guide, test apps and hardware diagnostics")
    parser.add_argument("--v8-native", type=Path, metavar="WORKER.orbimg",
                        help="embed a standalone V8 worker on the Live medium")
    parser.add_argument("--commands", type=Path, metavar="DIR",
                        help="include local ORBIMG v2 and v5 console commands in /pkg")
    parser.add_argument("--telegram-native", type=Path, metavar="ARCHIVE.tgz",
                        help="include the pinned offline Telegram profile on the boot FAT")
    args = parser.parse_args()
    if args.commands is not None:
        if args.commands.is_symlink() or not args.commands.is_dir():
            parser.error("--commands needs a local directory")
        args.commands = args.commands.resolve()
    if args.telegram_native:
        args.telegram_native = args.telegram_native.resolve()
        if not args.telegram_native.is_file():
            parser.error("--telegram-native needs a local desktop archive")
    if args.v8_native:
        args.v8_native = args.v8_native.resolve()
        if args.v8_native.suffix != ".orbimg" or not args.v8_native.is_file():
            parser.error("--v8-native needs a local .orbimg file")
    if not 4 <= args.profile_mib <= 1024:
        parser.error("--profile-mib must be from 4 to 1024")
    os.chdir(ROOT)
    selection = ["--v8-browser", args.v8_native] if args.v8_native else []
    if args.commands:
        selection.extend(["--commands", args.commands])
    packer = ["cargo", "run", "--locked", "--release", "-p", "orbita-build", "--"]
    subprocess.run([*packer, "pack-all", *selection], check=True)
    disk = "orbita-v8-browser-pkg.img" if args.v8_native else "orbita-pkg.img"
    if args.commands:
        disk = "orbita-commands-pkg.img"
    env = dict(os.environ, ORBITA_LIVE_PACKAGES=str(ROOT / "target" / disk))
    cache = "target/live-test-build" if args.test_kit else "target/live-build"
    features = "live-usb,test-kit" if args.test_kit else "live-usb"
    if args.v8_native:
        features += ",v8-browser"
    telegram = None
    if args.telegram_native:
        features += ",live-telegram"
        with tempfile.TemporaryDirectory() as td:
            prepared = Path(td) / "TELEGRAM.ORB"
            subprocess.run([*packer, "prepare-telegram", args.telegram_native, prepared], check=True)
            telegram = live["read_telegram"](prepared)
    engine = ["--no-default-features"] if args.v8_native else []
    subprocess.run(["cargo", "kernel", "--locked", *engine, "--features", features,
                    "--target-dir", cache], check=True, env=env)
    name = "Orbita-Live-Test" if args.test_kit else "Orbita-Live"
    if telegram is not None:
        name += "-Telegram"
    loader = ROOT / cache / "x86_64-orbita-uefi/release/orbita-kernel.efi"
    if args.v8_native:
        check_v8(loader)
    publish(loader, ROOT / "dist" / name,
            args.profile_mib, test_kit=args.test_kit, telegram=telegram)


if __name__ == "__main__":
    main()
