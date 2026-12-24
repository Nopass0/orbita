"""Publish only packages from the latest successful stock pack-all run."""
from pathlib import Path
import re
import shutil

ROOT = Path(__file__).resolve().parents[1]


def stage(root):
    target = root / "target"
    packages = target / "orbita-pkg"
    esp = target / "orbita-esp"
    dist = root / "dist"
    names = (target / "orbita-pkg.list").read_text(encoding="utf-8").splitlines()
    if not names or len(set(map(str.casefold, names))) != len(names):
        raise ValueError("empty or ambiguous package list")
    for name in names:
        if not re.fullmatch(r"[A-Za-z0-9_-]+\.orbpkg", name):
            raise ValueError(f"invalid package name {name!r}")
        if not (packages / name).is_file():
            raise FileNotFoundError(name)
    boot = esp / "EFI" / "BOOT"
    delivery = esp / "pkg"
    for path in (boot, delivery, dist):
        path.mkdir(parents=True, exist_ok=True)
        if not path.resolve().is_relative_to(root.resolve()):
            raise ValueError(f"unexpected output directory {path}")
    kernel = target / "x86_64-orbita-uefi/release/orbita-kernel.efi"
    shutil.copyfile(kernel, boot / "BOOTX64.EFI")
    (esp / "startup.nsh").write_text("fs0:\\EFI\\BOOT\\BOOTX64.EFI\n", encoding="ascii")
    for name in names:
        shutil.copyfile(packages / name, delivery / name)
    # Only stale generated bundles inside the ESP staging directory are retired.
    keep = {name.casefold() for name in names}
    for file in delivery.glob("*.orbpkg"):
        if file.name.casefold() not in keep and file.is_file():
            file.unlink()
    shutil.copyfile(kernel, dist / "orbita-x86_64-uefi.efi")
    shutil.copyfile(target / "orbita-pkg.img", dist / "orbita-pkg.img")
    print(f"Staged {len(names)} stock packages in ESP and dist/orbita-pkg.img")


if __name__ == "__main__":
    stage(ROOT)
