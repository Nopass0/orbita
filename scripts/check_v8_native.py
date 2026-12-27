"""Post-link regression checks for the V8-only kernel and browser package.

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
# The x86 decoder and its execution loop belong only to hosted tests.
# Check both Cargo's selected dependencies in CI and known strings here.
DECODER = (b"iced-x86", b"iced_x86", b"orbita-compat/src/cpu/", b"orbita-compat\\src\\cpu\\")
SDK_RUNTIME = (b"error  V8 process unavailable or request failed", b"__orbitaRandom", b"OBV1")
SDK_LEGACY = (b"invalid opcode (op=%d, pc=%d)", b"bytecode buffer overflow (op=%d, pc=%d)",
              b"bytecode function expected", b"QuickJS tests passed",
              b"QuickJS compilation or module test")


def inspect_sdk(package):
    """Detect stale SDK builds as well as a mismatched bundle name or target."""
    if len(package) < 32 or package[:16] != b"ORBEXEC\0" + struct.pack("<II", 1, 1):
        raise ValueError("expected an executable SDK package")
    meta, payload = struct.unpack_from("<II", package, 16)
    start = 24 + meta
    if (meta > 4096 or start + payload != len(package)
            or package[start:start + 8] != b"ORBIMG\x01\x01"):
        raise ValueError("expected an Orbita x86-64 SDK image")
    lines = package[24:start].splitlines()
    if [v for v in lines if v.startswith(b"name=")] != [b"name=browser"] or b"requires=ring3" not in lines:
        raise ValueError("expected the unprivileged browser package")
    if any(package.find(marker, start) < 0 for marker in SDK_RUNTIME):
        raise ValueError("missing browser SDK V8 client")
    if any(package.find(marker, start) >= 0 for marker in SDK_LEGACY):
        raise ValueError("stale browser SDK engine or diagnostic")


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
    if any(image.find(marker) >= 0 for marker in DECODER):
        raise ValueError("hosted x86 decoder in the native kernel")


def verify(path):
    """Inspect an EFI file without copying a large embedded delivery disk."""
    with path.open("rb") as source, mmap.mmap(source.fileno(), 0, access=mmap.ACCESS_READ) as image:
        inspect(image, REACTOR.read_bytes())
        print(f"V8_NATIVE_EFI_PASS {path.name} {len(image)} bytes, direct image, no QuickJS blob, V8 archive, x86 decoder or Linux adapter markers")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sdk", type=Path, help="check the browser.orbpkg on the application disk")
    parser.add_argument("kernels", type=Path, nargs="*")
    opts = parser.parse_args()
    if not opts.kernels and opts.sdk is None:
        parser.error("provide a kernel or --sdk PACKAGE")
    if opts.sdk is not None:
        with opts.sdk.open("rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as app:
            inspect_sdk(app)
            print(f"V8_NATIVE_SDK_PASS {opts.sdk.name} {len(app)} bytes, ring 3, V8 client")
    for kernel in opts.kernels:
        verify(kernel)
