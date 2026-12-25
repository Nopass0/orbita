"""Rebuild the WASM compiler artifact from the lockfile and pinned Rust.

Run from the repository root. Normal Orbita builds and guest compilations
use the checked-in bytes and need neither another compiler nor a network.
"""
import argparse
import hashlib
import os
from pathlib import Path
import subprocess
import zlib


def rebuild(root, out):
    target = "wasm32-unknown-unknown"
    registry = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")) / "registry/src"
    # Keep host and registry paths out of panic messages and the artifact.
    flags = ["-C", "link-arg=--max-memory=8388608",
             f"--remap-path-prefix={registry}=/registry",
             f"--remap-path-prefix={root}=/watc"]
    env = os.environ.copy()
    env.pop("RUSTFLAGS", None)
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    subprocess.run(["cargo", "build", "--locked", "--release",
                    "--manifest-path", str(root / "Cargo.toml"),
                    "--target-dir", str(out), "--target", target,
                    "-Zbuild-std=std,panic_abort"], check=True, env=env)
    data = (out / target / "release" / "orbita_watc.wasm").read_bytes()
    if not data.startswith(b"\0asm\x01\0\0\0") or len(data) > 2 * 1024 * 1024:
        raise ValueError("invalid or oversized compiler")
    for value in [root, registry]:
        if str(value).encode() in data:
            raise ValueError("unexpected local path in compiler")
    return data


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--write", action="store_true",
                   help="replace the bundled compiler after a deliberate toolchain change")
    p.add_argument("--target-dir", type=Path, default=Path("target/watc"))
    args = p.parse_args()
    root = Path(__file__).resolve().parent
    bundle = root / "watc.wasm.zlib"
    data = rebuild(root, args.target_dir.resolve())
    if args.write:
        packed = zlib.compress(data, 9)
        tmp = bundle.with_suffix(".tmp")
        tmp.write_bytes(packed)
        tmp.replace(bundle)
    if zlib.decompress(bundle.read_bytes()) != data:
        raise SystemExit("compiler differs from the bundled WebAssembly")
    print(f"watc.wasm: {len(data)} bytes, sha256 {hashlib.sha256(data).hexdigest()}")


if __name__ == "__main__":
    main()
