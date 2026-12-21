"""Build an isolated live USB distribution without accessing any block device."""
from pathlib import Path
import hashlib
import os
import runpy
import shutil
import subprocess
import tempfile
from zipfile import ZipFile, ZIP_DEFLATED

ROOT = Path(__file__).resolve().parents[1]
live = runpy.run_path(str(ROOT / "scripts/make-live-usb.py"))


def publish(efi, folder):
    loader = efi.read_bytes()
    live["verify_loader"](loader)
    folder.mkdir(parents=True, exist_ok=True)
    if folder.is_symlink() or ROOT not in folder.resolve().parents:
        raise ValueError("live output must stay within the working tree")
    with tempfile.TemporaryDirectory(dir=folder) as tmp:
        temp = Path(tmp)
        (temp / "BOOTX64.EFI").write_bytes(loader)
        (temp / "BOOTX64.sha256").write_text(hashlib.sha256(loader).hexdigest(), encoding="ascii")
        with (temp / "Orbita-Live-x86_64.img").open("xb") as image:
            live["write_image"](image, loader)
        shutil.copyfile(ROOT / "scripts/Orbita-USB.ps1", temp / "Orbita-USB.ps1")
        shutil.copyfile(ROOT / "docs/live-usb.md", temp / "live-usb.md")
        with (temp / "Orbita-Live-x86_64.img").open("rb") as image:
            digest = hashlib.file_digest(image, "sha256").hexdigest()
        (temp / "SHA256SUMS").write_text(f"{digest}  Orbita-Live-x86_64.img\n", encoding="ascii", newline="\n")
        # Never include files left by another build or supplied by the user.
        files = sorted(temp.iterdir())
        archive = temp / "Orbita-Live-USB.zip"
        with ZipFile(archive, "x", compression=ZIP_DEFLATED, compresslevel=3) as bundle:
            for f in files:
                bundle.write(f, f.name)
        for f in files:
            f.replace(folder / f.name)
        archive.replace(folder.resolve().parent / archive.name)
    print(f"Live files ready in {folder}. No physical drive was modified.")


def main():
    os.chdir(ROOT)
    subprocess.run(["cargo", "run", "--locked", "--release", "-p", "orbita-build", "--", "pack-all"], check=True)
    env = dict(os.environ, ORBITA_LIVE_PACKAGES=str(ROOT / "target/orbita-pkg.img"))
    # Reuse the Cargo cache. Only the Live folder receives this firmware.
    subprocess.run(["cargo", "kernel", "--locked", "--features", "live-usb", "--target-dir", "target/live-build"], check=True, env=env)
    publish(ROOT / "target/live-build/x86_64-orbita-uefi/release/orbita-kernel.efi", ROOT / "dist/Orbita-Live")


if __name__ == "__main__":
    main()
