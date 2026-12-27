#!/usr/bin/env python3
"""Create a KVM or WHP desktop distribution using a trusted test-kit EFI.

Build on the target x86-64 OS. Cargo reports the executable path, so an
old binary elsewhere in target/ or a software-CPU build cannot be selected.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import struct
import subprocess
import sys
import zipfile

import check_firmware_sources as firmware
from vm_distribution_notices import add_notices

ROOT = Path(__file__).resolve().parents[1]
WINDOWS = "x86_64-pc-windows-msvc"
LINUX = "x86_64-unknown-linux-gnu"


def pe_subsystem(data):
    if len(data) < 64 or data[:2] != b"MZ":
        return None
    offset, = struct.unpack_from("<I", data, 60)
    if (offset + 94 > len(data) or data[offset:offset + 6] != b"PE\0\0\x64\x86"
            or data[offset + 24:offset + 26] != b"\x0b\x02"):
        return None
    return struct.unpack_from("<H", data, offset + 24 + 68)[0]


def kernel(path):
    if path.is_symlink() or not path.is_file() or path.stat().st_size > 128 * 1024**2:
        raise ValueError("expected a regular desktop kernel")
    data = path.read_bytes()
    required = (b"orbita_vm_boot_v1", b"test-kit ready", b"Lab/Apps/hello.orbimg", b"GUI desktop")
    # Reject known instrumented and private-CA builds as well as kernels
    # lacking the direct entry. This is a profile check, not authentication.
    probes = (b"web-online: ", b"CONNECT ", b"host.orbita.test", "Изолированный тест HTTPS".encode())
    if any(marker in data for marker in probes):
        raise ValueError("a network probe is not a distributable desktop")
    if pe_subsystem(data) != 10 or not all(item in data for item in required):
        raise ValueError("expected a desktop test-kit EFI with the Orbita VM direct entry")
    firmware.inspect(data)
    return data


def binary(messages):
    found = []
    for event in messages:
        if event.get("reason") != "compiler-artifact":
            continue
        name = event["target"]["name"]
        if name.startswith("unicorn_engine"):
            raise ValueError("unexpected software CPU dependency")
        if name == "orbita-vm" and "bin" in event["target"]["kind"]:
            features = set(event["features"])
            if "window" not in features or "software" in features:
                raise ValueError("expected the hardware window profile")
            found.append(Path(event["executable"]))
    if len(found) != 1:
        raise ValueError("Cargo did not report exactly one host executable")
    return found[0]


def build(host):
    command = ["cargo", "build", "--locked", "--release", "-p", "orbita-vm",
               "--features", "window", "--message-format=json-render-diagnostics"]
    output = subprocess.check_output(command, cwd=ROOT)
    path = binary(json.loads(line) for line in output.splitlines())
    if not path.is_file() or path.is_symlink():
        raise ValueError("missing host executable")
    host_bytes = path.read_bytes()
    if host == WINDOWS:
        if pe_subsystem(host_bytes) != 3:
            raise ValueError("expected a Windows x86-64 console executable")
    elif host_bytes[:6] != b"\x7fELF\x02\x01" or host_bytes[18:20] != b"\x3e\x00":
        raise ValueError("expected a Linux x86-64 executable")
    return host_bytes


def package(files, output, executable):
    checksums = "".join(f"{hashlib.sha256(data).hexdigest()}  {name}\n"
                        for name, data in sorted(files.items()))
    entries = {**files, "SHA256SUMS.txt": checksums.encode("utf-8")}
    # Explicit names only. No existing VM disk, local directory tree, target
    # path or environment settings can enter the distribution.
    with zipfile.ZipFile(output, "x") as archive:
        for name, data in sorted(entries.items()):
            entry = zipfile.ZipInfo(name)
            entry.create_system = 3
            entry.external_attr = (0o100755 if name in executable else 0o100644) << 16
            archive.writestr(entry, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=6)
    with zipfile.ZipFile(output, "r") as archive:
        if set(archive.namelist()) != set(entries):
            raise RuntimeError("unexpected ZIP entries")
        for name, data in entries.items():
            if archive.read(name) != data:
                raise RuntimeError(f"archive verification failed for {name}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--efi", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True, help="new .zip file")
    args = parser.parse_args()
    if args.output.suffix.lower() != ".zip" or os.path.lexists(args.output):
        parser.error("choose a new .zip file")
    if platform.machine().lower() not in ("amd64", "x86_64") or sys.platform not in ("win32", "linux"):
        parser.error("build on Windows x64 or Linux x86-64")
    host = WINDOWS if sys.platform == "win32" else LINUX
    if "host: " + host not in subprocess.check_output(["rustc", "-vV"], cwd=ROOT, text=True).splitlines():
        parser.error(f"expected the {host} Rust toolchain")
    loader = "Start-Orbita.cmd" if host == WINDOWS else "Start-Orbita.sh"
    vm = "bin/orbita-vm.exe" if host == WINDOWS else "bin/orbita-vm"
    wrapper = (ROOT / "scripts" / ("test-kit-vm" + Path(loader).suffix)).read_text(encoding="utf-8")
    if host == WINDOWS:
        wrapper = wrapper.replace("\n", "\r\n")
    files = {"EFI/BOOT/BOOTX64.EFI": kernel(args.efi),
             loader: wrapper.encode("utf-8"),
             "README.md": (ROOT / "docs/test-kit-vm.md").read_bytes(),
             "Guide.md": (ROOT / "assets/test-kit/Старт.md").read_bytes(),
             vm: build(host)}
    add_notices(files, ROOT, host)
    args.output.parent.mkdir(exist_ok=True, parents=True)
    package(files, args.output, (loader, vm))
    print(hashlib.sha256(args.output.read_bytes()).hexdigest(), args.output.name)


if __name__ == "__main__":
    main()
