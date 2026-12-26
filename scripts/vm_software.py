#!/usr/bin/env python3
"""Build Orbita VM with the optional software CPU and launch a trusted kernel.

Keep compiler discovery local to Cargo's children. Never write system settings,
download binaries or invalidate unrelated target directories.
"""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def installations(env):
    if env.get("VSINSTALLDIR"):
        yield Path(env["VSINSTALLDIR"])
    base = Path(env.get("ProgramFiles(x86)", r"C:\Program Files (x86)"))
    vswhere = base / "Microsoft Visual Studio/Installer/vswhere.exe"
    if vswhere.is_file():
        found = subprocess.run(
            [str(vswhere), "-all", "-prerelease", "-products", "*", "-utf8",
             "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
             "-property", "installationPath"],
            capture_output=True, text=True, encoding="utf-8", check=False)
        if found.returncode == 0:
            yield from (Path(p) for p in found.stdout.splitlines() if p.strip())
    # Also handle an Insiders / BuildTools installation outside a developer shell.
    for key in ("ProgramFiles", "ProgramFiles(x86)"):
        if env.get(key):
            yield from sorted((Path(env[key]) / "Microsoft Visual Studio").glob("*/*"), reverse=True)


def configure_windows(env):
    """Prefer a working toolchain. Otherwise supply both paths to Ninja's parent."""
    roots = list(dict.fromkeys(installations(env)))
    paths = env.get("PATH", "")
    if not all(shutil.which(tool, path=paths) for tool in ("cmake.exe", "ninja.exe")):
        for root in roots:
            kit = root / "Common7/IDE/CommonExtensions/Microsoft/CMake"
            cmake, ninja = kit / "CMake/bin/cmake.exe", kit / "Ninja/ninja.exe"
            if cmake.is_file() and ninja.is_file():
                paths = os.pathsep.join([str(ninja.parent), str(cmake.parent), paths])
                break
    for tool in ("cmake.exe", "ninja.exe"):
        if not shutil.which(tool, path=paths):
            raise RuntimeError(f"{tool} missing. Install the Visual Studio C++ CMake tools "
                               "or put CMake and Ninja on PATH for the software CPU.")
    if not env.get("LIBCLANG_PATH"):
        candidates = []
        if env.get("ProgramFiles"):
            candidates.append(Path(env["ProgramFiles"]) / "LLVM/bin")
        for root in roots:
            candidates += [root / "VC/Tools/Llvm/x64/bin", root / "VC/Tools/Llvm/bin"]
        for folder in candidates:
            if (folder / "libclang.dll").is_file():
                env["LIBCLANG_PATH"] = str(folder)
                paths = os.pathsep.join([str(folder), paths])
                break
    env["PATH"] = paths


def commands(profile):
    phone = profile == "phone"
    gui = profile != "terminal"
    feature, suffix = {"phone": ("phone", "-phone"),
                       "desktop-test": ("test-kit", "-test")}.get(profile, ("", ""))
    target = "target/orbita-vm" + suffix if feature else "target"
    build = ["cargo", "kernel", "--locked"]
    if feature:
        build += ["--features", feature, "--target-dir", target]
    features = "software,window" if gui else "software"
    disk = "target/orbita-vm" + suffix + "-5g.img"
    run = ["cargo", "run", "--locked", "--release", "-p", "orbita-vm",
           "--features", features, "--", "boot",
           f"{target}/x86_64-orbita-uefi/release/orbita-kernel.efi", disk,
           "--accel=software", "--network", "--window" if gui else "--terminal"]
    if phone:
        run += ["--phone"]
    return build, run


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profile", choices=["terminal", "desktop", "phone", "desktop-test"])
    args = parser.parse_args()
    env = os.environ.copy()
    if os.name == "nt":
        configure_windows(env)
    for command in commands(args.profile):
        result = subprocess.run(command, env=env, cwd=ROOT, check=False)
        if result.returncode:
            return result.returncode
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, RuntimeError) as error:
        sys.exit(str(error))
