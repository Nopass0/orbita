"""Post-link regression check for the V8-only kernel, independent of the disk.

A diagnostic for known build artifacts, not authentication or a substitute
for launching a page. Also run qemu-web.py with --v8-direct.
"""
import argparse
import mmap
from pathlib import Path
import struct

ROOT = Path(__file__).resolve().parents[1]
REACTOR = ROOT / "crates/orbita-js/engine/engine.wasm.zlib"
DIRECT = b"/pkg/v8-engine.orbimg"
ARCHIVE = (b"/pkg/v8-engine.orbpkg", b"/pkg/v8.tgz")
# The loader's *rejection* filter still names /pkg/elf.orbpkg. Check
# runtime dispatch errors and the old command catalogue instead.
LEGACY = (b"run: invalid Linux ABI adapter", b"run: unsupported Linux ABI adapter",
          b"Linux ABI adapter missing from boot media", b"elf [OPTIONS] FILE [ARGS]")


def inspect(image, reactor):
    """Check the target architecture and the linked engine selection."""
    if len(image) < 64 or image[:2] != b"MZ":
        raise ValueError("missing DOS header")
    pe = struct.unpack_from("<I", image, 60)[0]
    if (pe < 64 or pe + 94 > len(image) or image[pe:pe + 6] != b"PE\0\0\x64\x86"
            or image[pe + 24:pe + 26] != b"\x0b\x02" or image[pe + 92:pe + 94] != b"\x0a\0"):
        raise ValueError("expected an x86-64 PE32+ EFI application")
    if image.find(DIRECT) < 0:
        raise ValueError("no direct V8 runtime path")
    if not reactor or image.find(reactor) >= 0:
        raise ValueError("expected a kernel without the QuickJS reactor")
    if any(image.find(name) >= 0 for name in ARCHIVE):
        raise ValueError("legacy V8 archive path in the native kernel")
    if any(image.find(marker) >= 0 for marker in LEGACY):
        raise ValueError("legacy Linux tools in the native kernel")


def verify(path):
    """Inspect an EFI file without copying a large embedded delivery disk."""
    with path.open("rb") as source, mmap.mmap(source.fileno(), 0, access=mmap.ACCESS_READ) as image:
        inspect(image, REACTOR.read_bytes())
        print(f"V8_NATIVE_EFI_PASS {path.name} {len(image)} bytes, direct image, no QuickJS blob, V8 archive or Linux adapter markers")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kernels", type=Path, nargs="+")
    for kernel in parser.parse_args().kernels:
        verify(kernel)
