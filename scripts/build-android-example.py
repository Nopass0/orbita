#!/usr/bin/env python3
"""Build a local example APK with Android's public SDK tools, outside the guest.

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


EXAMPLES = {
    "counter": ("Counter", "CounterActivity"),
    "calculator": ("Integer", "CalcActivity"),
    "words": ("Words", "WordsActivity"),
    "basket": ("Basket", "BasketActivity"),
    "jot": ("Jot", "JotActivity"),
    "transit": ("Transit", "TransitActivity"),
}


def build(tools, output, verify_only=False, example="counter"):
    signer = ("java", "-Xmx128m", "-cp", tools / "apksig.jar", SRC / "Sign.java", output)
    if verify_only:
        run(*signer)
        return
    with tempfile.TemporaryDirectory(prefix="orbita-android-") as tmp:
        root = Path(tmp)
        app, keys = root / "unsigned.apk", root / "test.p12"
        source = SRC.parent / example
        name = EXAMPLES[example][1]
        link = [tools / "aapt2", "link", "-o", app, "--manifest", source / "AndroidManifest.xml",
                "-I", tools / "android.jar"]
        classes = [source / f"{name}.java"]
        if example == "jot":
            classes.append(source / "PreviewActivity.java")
        if (source / "res").is_dir():
            bundle = root / "compiled.zip"
            run(tools / "aapt2", "compile", "--dir", source / "res", "-o", bundle)
            link.extend(["--java", root, bundle])
            classes.append(root / "dev/orbita" / example / "R.java")
        run(*link)
        compiler = (shutil.which("javac"),) if shutil.which("javac") else (
            "java", "-m", "jdk.compiler/com.sun.tools.javac.Main")
        run(*compiler, "-proc:none", "-source", "8", "-target", "8", "-Xlint:-options", "-g:none",
            "-classpath", tools / "android.jar", "-d", root, *classes)
        classes_dir = root / "dev/orbita" / source.name
        dex_classes = (sorted(classes_dir.glob("*.class")) if example in {"basket", "jot"}
                       else [classes_dir / f"{name}.class"])
        run("java", "-Xmx240m", "-cp", tools / "r8.jar", "com.android.tools.r8.D8",
            "--min-api", "26", "--lib", tools / "android.jar", "--output", root,
            *dex_classes)
        with zipfile.ZipFile(app, "a") as apk:
            apk.writestr(zipfile.ZipInfo("classes.dex"), (root / "classes.dex").read_bytes(),
                         compress_type=zipfile.ZIP_DEFLATED)
        run("keytool", "-genkeypair", "-storetype", "PKCS12", "-alias", "counter",
            "-keystore", keys, "-keyalg", "RSA", "-keysize", "2048", "-validity", "3650",
            "-dname", f"CN=Orbita {EXAMPLES[example][0]} Example", "-storepass", "temporary-counter")
        run(*signer, keys, app)
        run(tools / "aapt2", "dump", "badging", output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tools", type=Path, required=True, help="directory of Android SDK tools")
    samples = parser.add_mutually_exclusive_group()
    samples.add_argument("--calculator", action="store_const", dest="example", const="calculator",
                         help="compile Integer with Android XML resources")
    samples.add_argument("--words", action="store_const", dest="example", const="words",
                         help="compile Words with Android EditText")
    samples.add_argument("--basket", action="store_const", dest="example", const="basket",
                         help="compile Basket with helper classes, a scrolling list and long press")
    samples.add_argument("--transit", action="store_const", dest="example", const="transit",
                         help="compile Transit with ListActivity and ArrayAdapter")
    samples.add_argument("--jot", action="store_const", dest="example", const="jot",
                         help="compile Jot with explicit intents and a second private Activity")
    parser.set_defaults(example="counter")
    parser.add_argument("--out", type=Path)
    parser.add_argument("--verify-only", action="store_true", help="verify an existing --out APK")
    args = parser.parse_args()
    if args.out is None:
        args.out = Path("target") / (EXAMPLES[args.example][0] + ".apk")
    if not args.verify_only:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        if args.out.exists():
            parser.error("choose a fresh --out file to preserve the previous test package")
    build(args.tools.resolve(), args.out.resolve(), args.verify_only, args.example)
