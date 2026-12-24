#!/usr/bin/env python3
"""Rebuild the checked-in no_std QuickJS-NG reactor.

Requires Python 3.12+, clang-19, lld-19, wasi-libc and
libclang-rt-19-dev-wasm32. Pass the published .crate archive as an optional
argument to build offline. WASI_SYSROOT defaults to /usr.
"""

from hashlib import sha256
from os import environ
from pathlib import Path
import subprocess
import sys
from tarfile import open as taropen
from tempfile import TemporaryDirectory
from urllib.request import urlopen
from zlib import compress

SOURCE = "rquickjs-sys-0.15.0"
SHA256 = "a0204d8d85764c3e52c58764a91cfcd962d4f3eeb7cba6f37f570e86d4c3a940"
ENGINE = Path(__file__).resolve().parent.parent / "crates/orbita-js/engine"


def build(temp: Path) -> None:
    archive = Path(sys.argv[1]) if len(sys.argv) > 1 else temp / (SOURCE + ".crate")
    if len(sys.argv) < 2:
        url = "https://static.crates.io/crates/rquickjs-sys/" + archive.name
        with urlopen(url, timeout=60) as response:
            archive.write_bytes(response.read(8 * 1024 * 1024))
    if sha256(archive.read_bytes()).hexdigest() != SHA256:
        raise SystemExit("wrong QuickJS-NG archive checksum")
    with taropen(archive, "r:gz") as tar:
        tar.extractall(temp, filter="data")
    core = temp / SOURCE / "quickjs"
    # QuickJS bytecode is version-specific. The fixed browser bootstrap is
    # compiled and linked into the same private Wasm memory as its reader.
    sources = [core / f"{s}.c" for s in ("quickjs", "dtoa", "libregexp", "libunicode")]
    compiler = temp / "bootstrap"
    subprocess.run([
        environ.get("CC", "cc"), "-I" + str(core), "-DNDEBUG", "-D_GNU_SOURCE",
        ENGINE / "bootstrap.c", *sources, "-lm", "-lpthread", "-o", compiler,
    ], cwd=temp, check=True)
    root = ENGINE.parent.parent / "orbita-ui/src/apps/browser/script"
    bootstrap = b"".join((root / (name + ".js")).read_bytes()
                         for name in ("dom", "elements", "components", "web", "crypto", "encoding", "responsive", "streams", "browser", "history", "observers", "viewport", "media", "source", "captions", "storage", "shadow", "cssom", "scripts", "bridge"))
    compiled = subprocess.run([compiler], input=bootstrap, stdout=subprocess.PIPE,
                              cwd=temp, check=True).stdout
    (temp / "browser.inc").write_text(",".join(map(str, compiled)), encoding="ascii")
    print("bootstrap", sha256(bootstrap).hexdigest(), len(bootstrap), len(compiled))
    wasm = temp / "engine.wasm"
    subprocess.run(
        [
            environ.get("CLANG", "clang-19"),
            "--target=wasm32-wasi",
            "--sysroot=" + environ.get("WASI_SYSROOT", "/usr"),
            "-I" + str(core), "-I" + str(temp),
            # Select QuickJS's portable switch dispatch on Wasm. Clang
            # otherwise lowers the computed goto to one huge branch table.
            # Its maximum branch cost is charged at *every* JS opcode.
            "-O2", "-DNDEBUG", "-D_GNU_SOURCE", "-fno-ident", "-mbulk-memory",
            "-DEMSCRIPTEN", "-fno-jump-tables",
            "-mexec-model=reactor", "-Wl,-z,stack-size=1048576",
            "-Wl,--max-memory=16777216", "-Wl,--strip-all", "-Wl,--stack-first",
            ENGINE / "realm.c",
            *sources,
            "-o", wasm,
        ],
        cwd=temp, check=True,
    )
    raw = wasm.read_bytes()
    artifact = compress(raw, level=9)
    (ENGINE / "engine.wasm.zlib").write_bytes(artifact)
    print("wasm", sha256(raw).hexdigest(), len(raw))
    print("zlib", sha256(artifact).hexdigest(), len(artifact))


if __name__ == "__main__":
    with TemporaryDirectory(prefix="orbita-js-") as work:
        build(Path(work))
