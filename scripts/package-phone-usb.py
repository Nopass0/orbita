#!/usr/bin/env python3
"""Build Orbita Phone USB and archive only the executable, manual and notices."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import runpy
import subprocess
import sys

from vm_distribution_notices import add_notices

ROOT = Path(__file__).resolve().parents[1]
PACK = runpy.run_path(str(Path(__file__).with_name("package-test-kit-vm.py")))
WINDOWS, LINUX = PACK["WINDOWS"], PACK["LINUX"]
APP = "orbita-phone-usb"


def binary(messages):
    candidates = [event.get("executable") for event in messages
                  if event.get("reason") == "compiler-artifact"
                  and event["target"]["name"] == APP
                  and event["target"]["kind"] == ["bin"] and not event["profile"]["test"]]
    if len(candidates) != 1 or not candidates[0]:
        raise ValueError("expected a single cargo-built USB utility")
    return Path(candidates[0])


def executable(path, host):
    name = APP + (".exe" if host == WINDOWS else "")
    if path.name != name or path.is_symlink() or not path.is_file() or path.stat().st_size > 32 * 1024**2:
        raise ValueError("invalid USB utility executable")
    data = path.read_bytes()
    if host == WINDOWS:
        if PACK["pe_subsystem"](data) != 3:
            raise ValueError("expected Windows x64 console executable")
    elif host != LINUX or data[:6] != b"\x7fELF\x02\x01" or data[18:20] != b"\x3e\x00":
        raise ValueError("expected Linux x86-64 executable")
    return name, data


def archive(output, host, binary_path):
    name, data = executable(binary_path, host)
    files = {name: data, "README.md": (ROOT / "docs/phone-usb.md").read_bytes()}
    if host == WINDOWS:
        cmd = (ROOT / "scripts/phone-usb.cmd").read_text(encoding="ascii")
        files["Scan-USB.cmd"] = cmd.replace("\n", "\r\n").encode("ascii")
    add_notices(files, ROOT, host, phone_usb=True)
    output.parent.mkdir(parents=True, exist_ok=True)
    PACK["package"](files, output, (name,))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.output.suffix.lower() != ".zip" or os.path.lexists(args.output):
        parser.error("choose a new .zip path")
    if platform.machine().lower() not in ("amd64", "x86_64") or sys.platform not in ("linux", "win32"):
        parser.error("build on Windows x64 or Linux x86-64")
    host = WINDOWS if sys.platform == "win32" else LINUX
    if "host: " + host not in subprocess.check_output(["rustc", "-vV"], cwd=ROOT, text=True).splitlines():
        parser.error("unexpected Rust host compiler")
    output = subprocess.check_output(["cargo", "build", "--release", "--locked", "-p", APP,
                                      "--message-format=json-render-diagnostics"], cwd=ROOT)
    archive(args.output, host, binary(json.loads(line) for line in output.splitlines()))
    print(hashlib.sha256(args.output.read_bytes()).hexdigest(), args.output.name)


if __name__ == "__main__":
    main()
