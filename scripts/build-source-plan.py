"""Build only the tiny, pinned ring-3 reader for the test-source-plan kernel."""
import argparse
from hashlib import sha256
from pathlib import Path
import struct
import subprocess
import tempfile

SOURCE = Path(__file__).parent / "fixtures" / "source-command" / "reader.S"


READER_SHA256 = "e75a0754b5ee0683dd95f2ec607e4d00878fa92eda4a6c8bf942df910256686c"


def build(directory, source=SOURCE):
    directory = Path(directory)
    obj = directory / "reader.o"
    code = directory / "reader.text"
    subprocess.run(["as", "--64", "-o", obj, source], check=True)
    # Resolve the exact freestanding text and discard all build metadata.
    subprocess.run(["ld", "-m", "elf_x86_64", "-nostdlib", "--oformat", "binary",
                    "-Ttext", "0x400000", "-o", code, obj], check=True)
    data = code.read_bytes()
    if not 0 < len(data) <= 4096:
        raise ValueError("reader must fit in one page")
    return (struct.pack("<8s6I", b"ORBIMG\x02\x01", 1, 0x400000, 1, 0, 0, 0)
            + struct.pack("<4I", 0x400000, len(data), 4096, 5) + data)


def reader(directory):
    data = build(directory)
    if sha256(data).hexdigest() != READER_SHA256:
        raise ValueError("reader build disagrees with the kernel pin")
    return data


def copy_fixture(directory):
    """Build an independent raw command and a binary input in a new private directory."""
    root = Path(directory)
    old, obj = root / "old", root / "copy.o"
    subprocess.run(["as", "--64", "-o", obj, SOURCE.with_name("copy.S")], check=True)
    subprocess.run(["ld", "-m", "elf_x86_64", "-static", "-nostdlib", "-z", "max-page-size=4096",
                    "--build-id=none", "-s", "-T", SOURCE.with_name("copy.ld"), "-o", old, obj], check=True)
    data = b"Orbita copy\n" + bytes(range(256)) * 20
    with (root / "sample").open("xb") as f:
        f.write(data)
    return old.read_bytes(), data


def encode_hex(image):
    """Stable text representation of the complete pinned ORBIMG."""
    return b"".join(image[i:i + 32].hex().encode("ascii") + b"\n" for i in range(0, len(image), 32))


def fixture(out, *, embedded=False):
    """Disposable package disk. The unmodified input lives on a separate home volume."""
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        files = {} if embedded else {"source-reader.orbimg": reader(root)}
        files["fixture-mode.orbimg"] = build(root, SOURCE.with_name("mode.S"))
        for name, data in files.items():
            (root / name).write_bytes(data)
        if out.exists() or out.is_symlink():
            raise FileExistsError(out)
        subprocess.run(["mkfs.fat", "-C", "-F16", "-s", "2", "-n", "ORBITA",
                        "--invariant", out, "8192"], check=True)
        subprocess.run(["mmd", "-i", out, "::/pkg"], check=True)
        subprocess.run(["mcopy", "-i", out, *(root / name for name in files), "::/pkg"], check=True)
        subprocess.run(["fsck.fat", "-n", out], check=True)
        for name, data in files.items():
            stored = subprocess.check_output(["mcopy", "-i", out, "::/pkg/" + name, "-"])
            if data != stored:
                raise ValueError("reader fixture transfer mismatch")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--fixture", action="store_true",
                        help="build an 8 MiB FAT test disk with the reader and a mode-setting test command")
    parser.add_argument("--embedded", action="store_true",
                        help="omit the reader from the test package for test-source-embedded")
    parser.add_argument("--hex", action="store_true", help="emit the reproducible embedded reader text")
    args = parser.parse_args()
    if args.embedded and not args.fixture or args.hex and args.fixture:
        parser.error("--embedded requires --fixture and --hex writes only the reader")
    if args.fixture:
        fixture(args.output, embedded=args.embedded)
    else:
        with tempfile.TemporaryDirectory() as temp:
            image = reader(temp)
        with args.output.open("xb") as file:
            file.write(encode_hex(image) if args.hex else image)
    print(f"{sha256(args.output.read_bytes()).hexdigest()}  {args.output}")
