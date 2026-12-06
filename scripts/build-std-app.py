"""Build an ordinary Rust binary with Orbita's native, upstream Rust sysroot."""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
PORT = ROOT / "sdk/rust-std"
TARGET = ROOT / "targets/x86_64-unknown-orbita.json"
REVISION = "064405c5f7fbc7d41aa30b45da1e45a85777bd58"


def sources(cache):
    version = subprocess.check_output(["rustc", "-vV"], text=True)
    if f"commit-hash: {REVISION}" not in version.splitlines():
        raise ValueError("this rust-src port requires nightly-2026-12-03; select that toolchain with rustup")
    # A checkout may have converted this textual patch to CRLF. The
    # pinned rust-src archive uses LF; apply and cache the canonical bytes.
    patch = (PORT / "platform.patch").read_bytes().replace(b"\r\n", b"\n")
    key = hashlib.sha256(REVISION.encode() + patch).hexdigest()[:20]
    source = cache / ("library-" + key)
    if source.is_dir():
        return source
    sysroot = subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip()
    original = Path(sysroot) / "lib/rustlib/src/rust/library"
    if not (original / "Cargo.lock").is_file():
        raise ValueError("install rust-src for the selected toolchain")
    with tempfile.TemporaryDirectory(dir=cache) as tmp:
        staged = Path(tmp) / "library"
        shutil.copytree(original, staged)
        # A private git directory makes paths relative to the copied source even
        # when the destination lives in another Git working tree.
        subprocess.run(["git", "init", "-q"], cwd=staged, check=True)
        subprocess.run(
            ["git", "-c", "core.autocrlf=false", "apply", "--whitespace=nowarn", "-"],
            input=patch, cwd=staged, check=True,
        )
        shutil.rmtree(staged / ".git")
        try:
            staged.rename(source)
        except OSError:
            if not source.is_dir():  # another builder may have just published it
                raise
    return source


def build(manifest, name, output):
    cache = ROOT / "target/orbita-std"
    cache.mkdir(parents=True, exist_ok=True)
    library = sources(cache)
    env = dict(os.environ, __CARGO_TESTS_ONLY_SRC_ROOT=str(library))
    compiler = os.environ.get("ORBITA_CC", "clang" if os.name == "nt" or sys.platform == "darwin" else "cc")
    cc = [compiler]
    if "clang" in Path(compiler).stem:
        cc.append("--target=x86_64-unknown-none-elf")
    # The C CRT and SDK must use the guest target's x86-64 baseline.
    # Some host compilers default to AVX, which the guest does not enable.
    cc += ["-m64", "-march=x86-64", "-mtune=generic", "-mno-red-zone",
           "-O2", "-ffreestanding", "-fno-stack-protector",
           "-ffunction-sections", "-fdata-sections", "-fno-pic", "-fno-pie",
           "-I", ROOT / "sdk/c/include", "-c"]
    with tempfile.TemporaryDirectory(dir=cache) as tmp:
        work = Path(tmp)
        objects = []
        sdk = ROOT / "sdk/c"
        units = [sdk / source for source in (sdk / "sources.txt").read_text().splitlines()]
        for unit in [*units, PORT / "crt.c"]:
            obj = work / (unit.stem + ".o")
            subprocess.run([*cc, unit, "-o", obj], check=True)
            objects.append("-Clink-arg=" + str(obj))
        # Use the build graph of this app, including its dependency lockfile.
        # Cargo's pinned nightly accepts a private source root for build-std.
        target_dir = cache / "cargo"
        command = ["cargo", "rustc", "--locked", "--release", "--manifest-path", manifest,
                   "--bin", name, "--target", TARGET, "--target-dir", target_dir,
                   "-Zjson-target-spec", "-Zbuild-std=std,panic_abort",
                   "-Zbuild-std-features=compiler-builtins-mem", "--",
                   "-Crelocation-model=static", "-Clink-arg=-T" + str(PORT / "app.ld"),
                   "-Clink-arg=-eorb_main", *objects]
        # JSON events identify the artifact for this invocation even when other
        # packages share its binary name. Keep the final executable private.
        command.insert(command.index("--"), "--message-format=json-render-diagnostics")
        import json
        elf = None
        with subprocess.Popen(command, env=env, stdout=subprocess.PIPE, text=True) as child:
            for line in child.stdout:
                event = json.loads(line)
                if event.get("reason") == "compiler-artifact" and event.get("executable") and event["target"]["name"] == name:
                    elf = Path(event["executable"])
            if child.wait():
                raise ValueError("Cargo could not build the application")
        if not elf:
            raise ValueError("Cargo did not report a binary")
        shutil.copyfile(elf, output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("bin")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    try:
        build(args.manifest.resolve(), args.bin, args.output)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Orbita Rust std: {error}\n")
