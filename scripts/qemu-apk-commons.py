#!/usr/bin/env python3
"""Build pinned CommonsWare source with Android SDK tools. Run only in offline QEMU.

No Gradle scripts, annotation processors, host execution or persistent keys.
Use --source to read an offline copy of Selection/List/app/src/main.
"""
import hashlib
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import zipfile

HERE = Path(__file__).resolve().parent
release = runpy.run_path(str(HERE / "qemu-apk-release.py"))
android, require, tap = release["android"], release["require"], release["tap"]
contrast, fraction = android["contrast"], android["fraction"]

# Copyright (c) 2008-2012 CommonsWare, LLC. Apache License, Version 2.0.
# https://github.com/commonsguy/cw-omnibus/tree/f2ffeb687d002f4a41b52a6ef5bb2580eb6a4ed6/Selection/List
ROOT = ("https://raw.githubusercontent.com/commonsguy/cw-omnibus/"
        "f2ffeb687d002f4a41b52a6ef5bb2580eb6a4ed6/Selection/List/app/src/main/")
FILES = {
    "java/com/commonsware/android/list/ListViewDemo.java": (1_835,
        "7c874d49264c6541646fa282142573ad5361856812f1916be1f22798bf52f571"),
    "res/layout/main.xml": (505,
        "3d82ac53c6d65091a8519565700aa6049dcfa1be581d7e607b5245b6ae857257"),
    "AndroidManifest.xml": (773,
        "635f4380fa10b1cd5a0b0f246bb116186e2aa695b149b3527e52fd882e7e9745"),
    "res/values/strings.xml": (111,
        "b4563c7db426fc95718c6167c793167f79207b208b77c72ed9f459ba0dcc15f1"),
    "res/drawable-hdpi/ic_launcher.png": (5_154,
        "c86a16dae00b763dd0172910387dfd9bc631df5f64901fb23239144d7b5f859f"),
    "res/drawable-ldpi/ic_launcher.png": (1_994,
        "0348f082c31a501af1e7be0095461010dd2ac87b86dfa9b850a92b49197420dc"),
    "res/drawable-mdpi/ic_launcher.png": (2_800,
        "38189de7ebf2dfa2aec77ef943aced383270180b8668c94527bf88829e980803"),
    "res/drawable-xhdpi/ic_launcher.png": (7_812,
        "e43453bd98506de187f5575b0cf1c791fc4a8e80e61839c27693791db9914d71"),
}
TOOLS = {
    "aapt2": (6_448_048,
        "5c2d1f8c7a78809bddac9be986b28f1d59c5d7bc6d3c28ce58a6dd13ff328bd5"),
    "r8.jar": (17_787_931,
        "84f28f3934f983af27939460e6b7b5e617530bcf8d61d9f72bb035b6819ec900"),
    "apksig.jar": (506_969,
        "c070ed1394629d74641aa0906f60b2ffa1ee77e6366a1f93437f59717b1aeb89"),
    "android.jar": (12_947_757,
        "84072541cbb711eff89f7277100ff854929a446dba7ceb1b195c340e0b4fd3cb"),
}
SOURCE = "/home/user/Загрузки/List.apk"
SAVED = "/home/user/Android/com.commonsware.android.list.apk"
TITLE, BODY = (40, 128, 210, 156), (44, 168, 424, 912)


def build(args, work, *, files=FILES, url=ROOT, resources=None):
    # Inputs are source files and resources from the pinned project only.
    # No Gradle scripts, annotation processors or downloaded classes.
    entries = sorted(Path(name) for name in files
                     if name.startswith("java/") and name.endswith(".java"))
    if not 1 <= len(entries) <= 2 or any(path.parent != entries[0].parent for path in entries):
        raise ValueError("one or two source files in one application package required")
    package = entries[0].parent.relative_to("java")
    compiled = [work / package / path.with_suffix(".class").name for path in entries]

    def run(*command):
        subprocess.run(command, cwd=work, check=True, timeout=150)

    for name, info in TOOLS.items():
        release["materialize"](("", *info), work / name, args.tools / name, False)
    aapt = work / "aapt2"
    aapt.chmod(0o700)
    for name, info in files.items():
        target = work / name
        target.parent.mkdir(exist_ok=True, parents=True)
        local = args.source / name if args.source else None
        release["materialize"]((url + name, *info), target, local, args.download)

    app, apk = work / "unsigned.apk", work / "List.apk"
    assets, keys = work / "res.zip", work / "keys.p12"
    sdk = work / "android.jar"
    platform = sdk
    if resources is not None:
        # Some upstream layouts use platform styles from API 21. Reference
        # only the pinned resources. Class compilation still uses android.jar.
        platform = work / "android-all.jar"
        release["materialize"](("", 57_432_352,
            "edced221f686f89ad592b3354bb7fbfeca8537268298cc0d8a2b0b62e740316a"),
            platform, resources, False)
    run(aapt, "compile", "--dir", work / "res", "-o", assets)
    run(aapt, "link", "--manifest", work / "AndroidManifest.xml", "-I", platform, "--java", work,
        "-o", app, assets)
    javac = (shutil.which("javac"),) if shutil.which("javac") else (
        "java", "-m", "jdk.compiler/com.sun.tools.javac.Main")
    run(*javac, "-proc:none", "-g:none", "-source", "8", "-target", "8", "-Xlint:-options",
        "-cp", sdk, "-d", work, *(work / entry for entry in entries),
        work / package / "R.java")
    run("java", "-XX:ActiveProcessorCount=1", "-Xmx192m", "-cp", work / "r8.jar",
        "com.android.tools.r8.D8", "--min-api", "14", "--lib", sdk, "--output", work,
        *compiled)
    with zipfile.ZipFile(app, "a") as archive:
        archive.writestr(zipfile.ZipInfo("classes.dex"), (work / "classes.dex").read_bytes(),
                         compress_type=zipfile.ZIP_DEFLATED)
    run("keytool", "-genkeypair", "-storetype", "PKCS12", "-alias", "counter", "-keystore", keys,
        "-keyalg", "RSA", "-keysize", "2048", "-validity", "3650", "-dname", "CN=Orbita Test Only",
        "-storepass", "temporary-counter")
    run("java", "-XX:ActiveProcessorCount=1", "-Xmx96m", "-cp", work / "apksig.jar",
        HERE.parent / "crates/orbita-apk/tests/counter/Sign.java", apk, keys, app, "--api14")
    with zipfile.ZipFile(apk) as archive:
        layouts = sorted(p for p in files if p.startswith("res/layout/"))
        for name in ["AndroidManifest.xml", "classes.dex", "resources.arsc", *layouts]:
            print(name, hashlib.sha256(archive.read(name)).hexdigest())
    print("APK_COMMONS_BUILD_PASS", flush=True)
    return apk


def exercise(phone, read, wait, expected):
    require(read(SOURCE) == expected, "unexpected source bytes")
    review = android["review"](phone, False)
    require(read(SAVED) is None, "installed without approval")
    tap(phone, 340, 944, 2)
    wait()
    ready = phone.frame("installed", lambda f: fraction(f, review, android["SHEET"], 35) > 0.022)
    require(read(SAVED) == expected, "stored bytes differ")
    tap(phone, 340, 944, 2)
    initial = phone.frame("list", lambda f: fraction(f, ready, android["SHEET"]) > 0.07
                          and contrast(f, TITLE) < 10 and contrast(f, BODY) > 750)
    tap(phone, 150, 185)
    first = phone.frame("first", lambda f: contrast(f, TITLE) > 65
                        and fraction(f, initial, TITLE) > 0.012)
    phone.swipe(186, 842, 186, 207)
    phone.settle(2)
    phone.frame("scroll", lambda f: fraction(f, first, TITLE) < 0.005
                and fraction(f, first, BODY, 30) > 0.004)
    tap(phone, 170, 890)
    phone.frame("last", lambda f: contrast(f, TITLE) > 65 and fraction(f, first, TITLE) > 0.018)
    require(read(SOURCE) == read(SAVED) == expected, "application bytes changed")


if __name__ == "__main__":
    parser = release["arguments"](__doc__)
    parser.add_argument("--source", type=Path, help="local directory containing AndroidManifest.xml")
    parser.add_argument("--tools", required=True, type=Path, help="local SDK directory from docs/apk.md")
    args = release["parse"](parser)
    if bool(args.source) == bool(args.download):
        parser.error("use either --source or --download")
    with tempfile.TemporaryDirectory(prefix="orbita-commons-") as tmp:
        folder = Path(tmp).resolve()
        apk = build(args, folder)
        if not args.verify_only:
            release["check"](args, folder, apk, name="commons", runner=exercise,
                             source=SOURCE, saved=SAVED)
