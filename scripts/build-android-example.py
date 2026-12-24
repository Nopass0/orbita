#!/usr/bin/env python3
"""Build a local Counter or Integer APK with Android's public SDK tools, outside the guest.

Dependencies are supplied explicitly. No downloads, host app installation or
personal signing credentials. Only a fresh temporary test key is used.
"""
import argparse
from pathlib import Path
import shutil
import subprocess
import tempfile
import zipfile

SRC = Path(__file__).resolve().parents[1] / "crates/orbita-apk/tests/counter"


def run(*args):
    subprocess.run(args, check=True)


def build(tools, output, verify_only=False, calculator=False):
    signer = ("java", "-Xmx128m", "-cp", tools / "apksig.jar", SRC / "Sign.java", output)
    if verify_only:
        run(*signer)
        return
    with tempfile.TemporaryDirectory(prefix="orbitacounter-") as tmp:
        root = Path(tmp)
        app, keys = root / "unsigned.apk", root / "test.p12"
        source = SRC.parent / "calculator" if calculator else SRC
        name = "CalcActivity" if calculator else "CounterActivity"
        link = [tools / "aapt2", "link", "-o", app, "--manifest", source / "AndroidManifest.xml",
                "-I", tools / "android.jar"]
        classes = [source / f"{name}.java"]
        if calculator:
            bundle = root / "compiled.zip"
            run(tools / "aapt2", "compile", "--dir", source / "res", "-o", bundle)
            link.extend(["--java", root, bundle])
            classes.append(root / "dev/orbita/calculator/R.java")
        run(*link)
        compiler = (shutil.which("javac"),) if shutil.which("javac") else (
            "java", "-m", "jdk.compiler/com.sun.tools.javac.Main")
        run(*compiler, "-source", "8", "-target", "8", "-Xlint:-options", "-g:none",
            "-classpath", tools / "android.jar", "-d", root, *classes)
        run("java", "-Xmx240m", "-cp", tools / "r8.jar", "com.android.tools.r8.D8",
            "--min-api", "26", "--lib", tools / "android.jar", "--output", root,
            root / "dev/orbita" / source.name / f"{name}.class")
        with zipfile.ZipFile(app, "a") as apk:
            apk.writestr(zipfile.ZipInfo("classes.dex"), (root / "classes.dex").read_bytes(),
                         compress_type=zipfile.ZIP_DEFLATED)
        run("keytool", "-genkeypair", "-storetype", "PKCS12", "-alias", "counter",
            "-keystore", keys, "-keyalg", "RSA", "-keysize", "2048", "-validity", "3650",
            "-dname", "CN=Orbita Counter Example", "-storepass", "temporary-counter")
        run(*signer, keys, app)
        run(tools / "aapt2", "dump", "badging", output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tools", type=Path, required=True, help="directory of Android SDK tools")
    parser.add_argument("--calculator", action="store_true", help="compile Integer with Android XML resources")
    parser.add_argument("--out", type=Path)
    parser.add_argument("--verify-only", action="store_true", help="verify an existing --out APK")
    args = parser.parse_args()
    if args.out is None:
        args.out = Path("target/Integer.apk" if args.calculator else "target/Counter.apk")
    if not args.verify_only:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        if args.out.exists():
            parser.error("choose a fresh --out file to preserve the previous test package")
    build(args.tools.resolve(), args.out.resolve(), args.verify_only, args.calculator)
