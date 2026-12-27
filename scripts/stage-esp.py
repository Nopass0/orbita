"""Publish only packages from the latest successful stock pack-all run."""
from pathlib import Path
import re
import os
import sys
import shutil

ROOT = Path(__file__).resolve().parents[1]


def qemu_mode(root, mode):
    """Pass the requested mode to the kernel as well as to QEMU's video device."""
    if not re.fullmatch(r"[1-9][0-9]{3}x[1-9][0-9]{2,3}", mode):
        raise ValueError("ORBITA_RES must be WIDTHxHEIGHT")
    width, height = map(int, mode.split("x"))
    if not (1024 <= width <= 1920 and 720 <= height <= 1080):
        raise ValueError("ORBITA_RES must be within 1024x720..1920x1080")
    esp = root / "target/orbita-esp"
    path = esp / "orbita-mode.txt"
    if esp.is_symlink() or path.is_symlink() or not esp.resolve().is_relative_to(root.resolve()):
        raise ValueError(f"unexpected boot volume {esp}")
    if path.exists() and (not path.is_file() or path.stat().st_nlink != 1):
        raise ValueError(f"unexpected video mode file {path}")
    path.write_bytes(mode.encode("ascii"))
    print(f"Desktop GOP request {mode}")


def stage(root):
    root = root.resolve()
    target = root / "target"
    packages = target / "orbita-pkg"
    esp = target / "orbita-esp"
    dist = root / "dist"
    boot = esp / "EFI" / "BOOT"
    delivery = esp / "pkg"
    manifest = target / "orbita-pkg.list"
    kernel = target / "x86_64-orbita-uefi/release/orbita-kernel.efi"
    disk = target / "orbita-pkg.img"
    # Validate ancestors before creating even a directory outside the tree.
    for path in (target, packages, esp, boot.parent, boot, delivery, dist):
        if (path.is_symlink() or not path.resolve().is_relative_to(root)
                or path.exists() and not path.is_dir()):
            raise ValueError(f"unexpected staging directory {path}")
    for path in (manifest, disk, kernel):
        if (path.is_symlink() or not path.is_file()
                or not path.resolve().is_relative_to(target)):
            raise ValueError(f"unexpected staging input {path}")
    names = manifest.read_text(encoding="utf-8").splitlines()
    if "v8-engine.orbimg" not in names:
        raise ValueError("missing v8-engine.orbimg in stock package list")
    if len(set(map(str.casefold, names))) != len(names):
        raise ValueError("ambiguous package list")
    for name in names:
        if (name != "v8-engine.orbimg" and (not re.fullmatch(r"[A-Za-z0-9_-]+\.orbpkg", name)
                or name.casefold() in ("elf.orbpkg", "v8-engine.orbpkg"))):
            raise ValueError(f"invalid package name {name!r}")
        if (packages / name).is_symlink() or not (packages / name).is_file():
            raise FileNotFoundError(name)
    with (packages / "v8-engine.orbimg").open("rb") as worker:
        if worker.read(8) != b"ORBIMG\x02\x01":
            raise ValueError("expected a direct V8 process image")
    # Never silently ship or remove a manually added process from an old ESP.
    if delivery.exists():
        for path in delivery.iterdir():
            if (path.suffix.lower() == ".orbimg"
                    and os.path.normcase(path.name) != "v8-engine.orbimg"):
                raise ValueError(f"unexpected process image {path}")
    for path in (boot, delivery, dist):
        path.mkdir(parents=True, exist_ok=True)
    outputs = [boot / "BOOTX64.EFI", esp / "startup.nsh", dist / "orbita-x86_64-uefi.efi",
               dist / "orbita-pkg.img", *(delivery / name for name in names)]
    for path in outputs:
        if path.is_symlink() or (path.exists() and (not path.is_file() or path.stat().st_nlink != 1)):
            raise ValueError(f"unexpected output file {path}")
    shutil.copyfile(kernel, boot / "BOOTX64.EFI")
    (esp / "startup.nsh").write_text("fs0:\\EFI\\BOOT\\BOOTX64.EFI\n", encoding="ascii")
    for name in names:
        shutil.copyfile(packages / name, delivery / name)
    # Only stale generated bundles inside the ESP staging directory are retired.
    keep = {os.path.normcase(name) for name in names}
    for file in delivery.iterdir():
        if (file.suffix.lower() == ".orbpkg" and os.path.normcase(file.name) not in keep
                and (file.is_file() or file.is_symlink())):
            file.unlink()
    shutil.copyfile(kernel, dist / "orbita-x86_64-uefi.efi")
    shutil.copyfile(disk, dist / "orbita-pkg.img")
    print(f"Staged {len(names)} stock packages in ESP and dist/orbita-pkg.img")


if __name__ == "__main__":
    if sys.argv[1:] == ["--qemu-mode"]:
        qemu_mode(ROOT, os.environ.get("ORBITA_RES") or "1280x720")
    elif len(sys.argv) == 1:
        stage(ROOT)
    else:
        raise SystemExit("usage: stage-esp.py [--qemu-mode]")
