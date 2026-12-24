#!/usr/bin/env python3
"""Build and check Orbita's own Java fixtures with a JDK 17+ on the host.

Only the newly compiled examples under a temporary directory are executed.
No input class file or external JAR is run by this script.
"""
import argparse
from pathlib import Path
import shutil
import subprocess
import tempfile

SAMPLES = Path(__file__).resolve().parents[1] / "crates/orbita-jvm/tests/examples"


def tool(name, fallback):
    binary = shutil.which(name)
    return [binary] if binary else ["java", "-m", fallback]


def check(expected, *arguments):
    actual = subprocess.check_output(["java", "-Xmx48m", *arguments],
                                     timeout=10, encoding="utf-8")
    if actual.strip() != expected:
        raise RuntimeError(f"{actual!r} != {expected!r}")
    print(expected)


def build(output, verify):
    compiler = tool("javac", "jdk.compiler/com.sun.tools.javac.Main")
    archive = tool("jar", "jdk.jartool/sun.tools.jar.Main")
    with tempfile.TemporaryDirectory(prefix="orbita-java-") as name:
        root = Path(name)
        for source, release in (("Sum.java", "8"), ("Orbit.java", "17")):
            subprocess.run([*compiler, "-source", release, "-target", release, "-g:none", "-Xlint:-options",
                            "-encoding", "UTF-8", "-d", root, SAMPLES / source], check=True)
        jar = root / "orbit.jar"
        subprocess.run([*archive, "--create", "--file", jar, "--main-class", "demo.Orbit",
                        "--date=2026-01-01T00:00:00Z", "-C", root, "demo/Orbit.class"], check=True)
        entries = ("checkout/Order", "checkout/Labels", "rates/Price")
        subprocess.run([*compiler, "-source", "17", "-target", "17", "-g:none", "-Xlint:-options",
                        "-encoding", "UTF-8", "-d", root,
                        *(SAMPLES / f"{entry}.java" for entry in entries)], check=True)
        order = root / "order.jar"
        files = [arg for entry in entries for arg in ("-C", root, f"{entry}.class")]
        subprocess.run([*archive, "--create", "--file", order, "--main-class", "checkout.Order",
                        "--date=2026-01-01T00:00:00Z", *files], check=True)
        check("Items 3 = 447", "-jar", order)
        check("Items 7 = 1043", "-jar", order, "7")
        check("Sum = 31", "-cp", root, "Sum")
        check("Total = 31", "-cp", root, "Sum", "Total")
        check("F(10) = 55", "-jar", jar)
        check("F(20) = 6765", "-jar", jar, "20")
        if verify:
            for filename in ("Sum.class", "orbit.jar", "order.jar"):
                if (output / filename).read_bytes() != (root / filename).read_bytes():
                    raise RuntimeError(f"{filename} differs. Check the JDK version and source.")
            return
        output.mkdir(parents=True, exist_ok=True)
        for filename in ("Sum.class", "orbit.jar", "order.jar"):
            if (output / filename).exists():
                raise FileExistsError(f"Choose a new destination for {filename}.")
        for filename in ("Sum.class", "orbit.jar", "order.jar"):
            shutil.copyfile(root / filename, output / filename)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=Path("target/java-examples"))
    parser.add_argument("--verify", action="store_true", help="compare --out with a fresh build")
    args = parser.parse_args()
    build(args.out.resolve(), args.verify)
