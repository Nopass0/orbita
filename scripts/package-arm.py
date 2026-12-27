#!/usr/bin/env python3
"""Create a portable Orbita Phone bundle for QEMU virt (ARM64)."""
import argparse
from pathlib import Path
import runpy
from zipfile import BadZipFile

try:
    import orbita_arm
    import check_firmware_sources
except ModuleNotFoundError:
    from scripts import orbita_arm, check_firmware_sources


HERE = Path(__file__).resolve().parent
IMAGE = "orbita-phone-arm64.Image"
common = runpy.run_path(str(HERE / "package-uefi.py"))


def assemble(output, kernel):
    """Use an explicit manifest. No saved volumes, firmware, debug logs or host paths."""
    image = orbita_arm.image(kernel)
    check_firmware_sources.verify(image)
    return common["write_archive"](output, {
        IMAGE: image,
        "run.py": HERE / "orbita_arm.py",
        "orbita_disk.py": HERE / "orbita_disk.py",
        "orbita_devices.py": HERE / "orbita_devices.py",
        "orbita_port.py": HERE / "orbita_port.py",
        "orbita_sensors.py": HERE / "orbita_sensors.py",
        "orbita_camera.py": HERE / "orbita_camera.py",
        "camera.mjpg": b"".join(common["camera_frames"](common["DEMO"])),
        "README.txt": HERE / "arm-readme.txt",
    })


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", type=Path, default=HERE.parent / "target" / IMAGE)
    parser.add_argument("--out", type=Path, required=True, help="new output ZIP path")
    args = parser.parse_args()
    try:
        checksum = assemble(args.out, args.image)
    except (OSError, ValueError, BadZipFile) as error:
        parser.error(str(error))
    print(f"{checksum}  {args.out.name}")


if __name__ == "__main__":
    main()
