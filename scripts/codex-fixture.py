#!/usr/bin/env python3
"""Create a local test disk with the original Linux x64 Codex CLI or its Orbita image.

The npm archive is only read. No program, package script or helper from it
runs on the development machine. Supply a local archive or use --download.
The resulting disk is for an offline disposable test, never a system update.
"""
import argparse
from hashlib import sha256, sha512
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile
from urllib.request import urlopen

VERSION = "0.180.0"
URL = f"https://registry.npmjs.org/@openai/codex/-/codex-{VERSION}-linux-x64.tgz"
ARCHIVE = ("27834356eb39a264c22bea2737e6bc28551c5e63f675d737141fc53e292b1907"
           "c8539789c8c67fe60bb96efa78f7ef696dbbf1d98c0ee950ccaa64fe6ab73242")
MEMBER = "package/vendor/x86_64-unknown-linux-musl/bin/codex"
SIZE = 317412152
BINARY = "046cfe6da4cb02263537141873d63f8a7b457062aabc4a47d99a08c37ccec51b"


def copy_checked(source, dest, hasher, limit):
    total = 0
    while block := source.read(1024 * 1024):
        total += len(block)
        if total > limit:
            raise ValueError("input exceeds expected size")
        if dest is not None:
            dest.write(block)
        hasher.update(block)
    return total, hasher.hexdigest()


def extract(archive, output):
    with archive.open("rb") as stream:
        if copy_checked(stream, None, sha512(), 180 << 20)[1] != ARCHIVE:
            raise ValueError("unexpected npm archive digest")
        stream.seek(0)
        with tarfile.open(fileobj=stream, mode="r|gz") as tgz:
            for member in tgz:
                if member.name != MEMBER:
                    continue
                if not member.isfile() or member.size != SIZE:
                    raise ValueError("unexpected Codex archive member")
                with tgz.extractfile(member) as source, output.open("xb") as dest:
                    result = copy_checked(source, dest, sha256(), SIZE)
                if result != (SIZE, BINARY):
                    raise ValueError("unexpected Codex binary digest")
                return
    raise ValueError("archive does not contain the Linux x64 CLI")


def build(args):
    out = args.output.absolute()
    if out.exists() or out.is_symlink():
        raise FileExistsError(out)
    out.parent.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(dir=out.parent) as tmp:
        root = Path(tmp)
        archive = args.archive
        if args.download:
            archive = root / "codex.tgz"
            with urlopen(URL, timeout=90) as source, archive.open("xb") as dest:
                copy_checked(source, dest, sha512(), 180 << 20)
        binary = root / "codex-linux"
        extract(archive, binary)
        disk = root / "test.img"
        subprocess.run(["mkfs.fat", "-F", "16", "-C", disk, "360448"], check=True)
        subprocess.run(["mmd", "-i", disk, "::/pkg"], check=True)
        name = "codex" if args.short_name else "codex-linux"
        expected = SIZE, BINARY
        if args.import_using:
            name = "codex.orbimg"
            image = root / name
            subprocess.run([args.import_using, "import", binary, image], check=True)
            subprocess.run([args.import_using, "verify", image], check=True)
            with image.open("rb") as stream:
                if stream.read(8) != b"ORBIMG\x02\x01":
                    raise ValueError("not a native console image")
                stream.seek(0)
                expected = copy_checked(stream, None, sha256(), (512 << 20) + 4096)
            binary = image
        subprocess.run(["mcopy", "-i", disk, binary, "::/pkg/" + name], check=True)
        for app in ("hello.orbpkg", "sysinfo.orbpkg"):
            subprocess.run(["mcopy", "-i", disk, args.packages / app, "::/pkg/"], check=True)
        with subprocess.Popen(["mtype", "-i", disk, "::/pkg/" + name],
                              stdout=subprocess.PIPE) as readback:
            result = copy_checked(readback.stdout, None, sha256(), expected[0])
            if readback.wait() or result != expected:
                raise ValueError("read-back verification failed")
        os.link(disk, out)
        print(f"{out}: /pkg/{name} ({expected[0]} bytes) SHA-256 {expected[1]}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--archive", type=Path, help=URL)
    source.add_argument("--download", action="store_true", help=f"fetch {URL}")
    parser.add_argument("--packages", type=Path, default=Path("target/orbita-pkg"))
    kind = parser.add_mutually_exclusive_group()
    kind.add_argument("--import-using", type=Path, help="path to orbita-build to ship only codex.orbimg")
    kind.add_argument("--short-name", action="store_true", help="exercise short FAT name case flags")
    parser.add_argument("output", type=Path)
    build(parser.parse_args())
