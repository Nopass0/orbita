#!/usr/bin/env python3
"""Check that firmware links neither a source object reader nor a hosted CPU.

The dependency scan uses normal edges only. Build scripts on the host may
read Linux objects. The final image scan is a regression test for previously
linked code, not authentication or a replacement for guest execution tests.
"""
import argparse
import mmap
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
TARGETS = {
    "desktop": ("orbita-kernel", "x86_64-unknown-uefi"),
    "desktop-sse2": ("orbita-kernel", "targets/x86_64-orbita-uefi.json"),
    "phone": ("orbita-handset", "aarch64-unknown-none"),
}
DECODER = (b"iced-x86", b"iced_x86", b"orbita-compat/src/cpu/", b"orbita-compat\\src\\cpu\\")
# Legacy input signatures and the name of the refused package are valid
# negative checks in firmware. Match actual parser paths and diagnostics.
IMPORTER = (b"orbita-compat/src/native/pie.rs", b"orbita-compat\\src\\native\\pie.rs",
            b"orbita-sdk/src/package/linker.rs", b"orbita-sdk\\src\\package\\linker.rs",
            b"expected a static x86-64 ELF program", b"classic link output too large",
            b"run: unsupported ELF image", b"Expected a console ORBIMG, ELF64",
            b"expected little endian x86_64 ELF", b"Open an EXE, ELF, JAR or CLASS file")


def inspect(image):
    if any(image.find(marker) >= 0 for marker in DECODER):
        raise ValueError("hosted x86 decoder in the native kernel")
    if any(image.find(marker) >= 0 for marker in IMPORTER):
        raise ValueError("Linux source importer in firmware")


def check_graph(tree, package, *, software_sha=None):
    """Check all versions, including an unexpected second parser dependency."""
    present = set()
    for line in tree.splitlines():
        # --prefix none --format '{p} [{f}]' and Cargo's duplicate marker.
        row = re.fullmatch(r"(\S+) v\S+(?: .+)? \[([^\]]*)\](?: \(\*\))?", line)
        if not row:
            raise ValueError(f"unrecognised Cargo package row: {line!r}")
        name, enabled = row.groups()
        present.add(name)
        features = set(enabled.split(","))
        if name == "sha2" and software_sha is not None:
            if ("force-soft" in features) != software_sha:
                raise ValueError(f"unexpected sha2 force-soft selection: {line}")
        if name == "iced-x86":
            raise ValueError("hosted x86 decoder in firmware dependencies")
        if name == "object" and ("elf" in features or "pe" not in features):
            raise ValueError("firmware must select the PE reader without ELF")
        if name == "orbita-linux-abi" and "tools" in features:
            raise ValueError("host Linux ABI tools in firmware dependencies")
    if software_sha is not None and "sha2" not in present:
        raise ValueError("missing sha2 dependency")
    if missing := {package, "orbita-compat", "object"} - present:
        raise ValueError(f"incomplete firmware graph: {sorted(missing)}")


def graph(profile):
    package, target = TARGETS[profile]
    # A runner may set CARGO_TERM_COLOR=always. Keep the duplicate marker
    # machine-readable without relaxing the package or feature checks.
    command = ["cargo", "tree", "--color", "never", "--locked", "-p", package,
               "--target", target,
               "--edges", "normal", "--prefix", "none", "--format", "{p} [{f}]"]
    if profile == "desktop-sse2":
        # Check the combined graph a user actually boots. A direct kernel
        # edge can otherwise turn off runtime CPU dispatch for every crate.
        command.extend(["-Zjson-target-spec", "--features", "live-telegram,test-kit,v8-browser"])
    tree = subprocess.check_output(command, cwd=ROOT, text=True)
    check_graph(tree, package, software_sha={"desktop": True, "desktop-sse2": False}.get(profile))
    print("FIRMWARE_GRAPH_PASS", package, target)


def verify(path):
    with path.open("rb") as file, mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as data:
        inspect(data)
    print("FIRMWARE_SOURCE_CHECK_PASS", path.name)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--graph", choices=TARGETS)
    parser.add_argument("images", type=Path, nargs="*")
    args = parser.parse_args()
    if not (args.graph or args.images):
        parser.error("specify a firmware graph or image")
    try:
        if args.graph:
            graph(args.graph)
        for image in args.images:
            verify(image)
    except (ValueError, OSError) as exc:
        parser.error(str(exc))
