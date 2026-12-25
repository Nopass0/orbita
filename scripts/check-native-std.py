"""Run the same process and TCP contracts as std-demo on the host OS."""

import os
from pathlib import Path
import subprocess
import tempfile


SOURCE = Path(__file__).resolve().parents[1] / "tests/ports/rust-std/src"


def check(directory, name, source, *, flags=(), args=()):
    binary = directory / (name + (".exe" if os.name == "nt" else ""))
    subprocess.run(
        ["rustc", "--edition", "2024", *flags, SOURCE / source, "-o", binary],
        check=True,
    )
    subprocess.run([binary, *args], check=True, timeout=30)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="orbita-std-") as work:
        check(Path(work), "child", "bin/std-exit.rs", args=("--parent-test",))
        check(Path(work), "socket", "half_close.rs", flags=("--test",))
