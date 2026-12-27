"""Prepare the verified, optional desktop volume. No package files run here."""
import gzip
from hashlib import sha256
import io
import lzma
from pathlib import Path
import runpy
import struct
import sys
import tarfile

HERE = Path(__file__).resolve().parent
LOCK = HERE.parent / "crates/orbita-linux-abi/profiles/telegram.lock"
LIMIT = 384 << 20
CHUNK = 256 << 10
MAGIC = b"ORBRDY01"


def deb_data(package):
    """Locate the data member of a pinned Debian 2.0 package, skipping scripts."""
    if not package.startswith(b"!<arch>\n"):
        raise ValueError("invalid Debian package")
    offset = 8
    for expected in ("debian-binary", "control.tar", "data.tar"):
        h = package[offset:offset+60]
        if len(h) != 60 or h[58:] != b"`\n":
            raise ValueError("invalid Debian member")
        name = h[:16].decode("ascii").strip().rstrip("/")
        if name not in (expected, expected+".xz", expected+".gz"):
            raise ValueError("unsupported Debian member")
        n = int(h[48:58].decode("ascii"))
        start = offset + 60
        if n < 0 or n > len(package)-start:
            raise ValueError("short Debian member")
        if expected == "debian-binary" and (name != expected or package[start:start+n] != b"2.0\n"):
            raise ValueError("not a Debian 2.0 package")
        if expected == "data.tar":
            return name, memoryview(package)[start:start+n]
        offset = start + n + n % 2


def append_tar(target, data, name):
    stream = io.BytesIO(data)
    if name.endswith(".xz"):
        stream = lzma.LZMAFile(stream)
    elif name.endswith((".gz", ".tgz")):
        stream = gzip.GzipFile(fileobj=stream)
    elif not name.endswith(".tar"):
        raise ValueError("unsupported member compression")
    begin = len(target)
    with stream:
        while chunk := stream.read(CHUNK):
            if len(target) + len(chunk) > LIMIT:
                raise ValueError("prepared image exceeds the desktop heap budget")
            target.extend(chunk)
    if len(target) == begin or len(target) % 512:
        raise ValueError("misaligned or empty tar stream")


def prepare(source, packages):
    packages = list(packages)
    verified = {}
    validate = runpy.run_path(str(HERE / "elf_profile.py"))["verify"]
    validate(source, packages, retain=verified)
    body = bytearray()
    catalog = sha256()
    for key, size, digest, url in packages:
        catalog.update(f"{key} {size} {digest}\n".encode("ascii"))
        data = verified.pop(key)
        name = url
        if url.endswith(".deb"):
            name, data = deb_data(data)
        append_tar(body, data, name)
    # Store::tar accepts concatenated 512-byte streams including zero padding.
    # Authenticate every block before the in-memory parser can see its bytes.
    view = memoryview(body)
    hashes = b"".join(sha256(view[i:i+CHUNK]).digest() for i in range(0, len(view), CHUNK))
    table = MAGIC + struct.pack("<Q", len(body)) + catalog.digest() + hashes
    return table, body


def write_image(source, output, packages, pin):
    table, body = prepare(source, packages)
    actual = f"{len(body)} {sha256(table).hexdigest()}"
    if pin.strip() != actual:
        raise ValueError("prepared profile does not match the compiled pin")
    output.write(table)
    output.write(body)


if __name__ == "__main__":
    fixture = runpy.run_path(str(HERE / "elf-fixture.py"))
    try:
        write_image(sys.stdin.buffer, sys.stdout.buffer, fixture["catalog"](["telegram"]),
                    LOCK.read_text(encoding="ascii"))
    except (EOFError, OSError, ValueError, lzma.LZMAError, tarfile.TarError) as exc:
        sys.exit(f"invalid ready volume: {exc}")
