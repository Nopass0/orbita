#!/usr/bin/env python3
"""Build a FAT16 disk containing only the verified Orbita v5 save probe."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

SOURCE = Path(__file__).resolve().parents[1] / "elf/desktop-replace.c"
PROGRAM = "orb-save"


def build(builder, root, output, compiler):
    builder = builder.resolve(strict=True)
    root = root.resolve(strict=True)
    output.mkdir(parents=True)
    with tempfile.TemporaryDirectory(dir=output) as tmp:
        work = Path(tmp).resolve()

        def run(*command):
            subprocess.run(command, cwd=work, check=True, timeout=90)

        image = f"{PROGRAM}.orbimg"
        disk = "save.img"
        run(compiler, "-std=c17", "-O2", "-Wall", "-Wextra", "-Werror", "-fPIE", "-pie",
            "-Wl,-z,now", SOURCE, "-o", PROGRAM)
        run(builder, "import-linux", root, work / PROGRAM, work / image)
        run(builder, "verify", work / image)
        payload = (work / image).read_bytes()
        if payload[:8] != b"ORBIMG\x05\x01" or int.from_bytes(payload[8:12], "little") != len(payload):
            raise ValueError("expected a complete ORBIMG v5")
        run("mkfs.fat", "-C", "-F16", "-s", "2", "-n", "ORBITA", "--invariant", disk, "8192")
        run("mmd", "-i", disk, "::/pkg")
        run("mcopy", "-i", disk, image, "::/pkg/")
        run("fsck.fat", "-n", disk)
        copied = subprocess.check_output(["mcopy", "-i", work / disk, f"::/pkg/{image}", "-"],
                                         timeout=20)
        if copied != payload:
            raise ValueError("the package did not survive the FAT round trip")
        data = (work / disk).read_bytes()
        if len(data) != 8 << 20 or data[54:62] != b"FAT16   ":
            raise ValueError("expected an 8 MiB FAT16 command disk")
        manifest = {name: hashlib.sha256(content).hexdigest()
                    for name, content in [(image, payload), (disk, data)]}
        (work / disk).rename(output / disk)
        (output / "sha256.json").write_text(json.dumps(manifest, indent=2) + "\n")
        print(f"Verified {output / disk} with {len(payload)} imported bytes", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", required=True, type=Path, help="pinned Debian 13 amd64 root")
    parser.add_argument("--builder", type=Path, default=Path("target/release/orbita-build"))
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--compiler", default="x86_64-linux-gnu-gcc")
    args = parser.parse_args()
    if args.out.exists():
        parser.error("use a new output directory")
    build(args.builder, args.root, args.out, args.compiler)
