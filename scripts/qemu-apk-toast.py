#!/usr/bin/env python3
"""Check the original Hello World Toast release offline on an isolated Orbita phone."""
from functools import partial
import json
from pathlib import Path
import runpy
import subprocess
import tempfile

import arm_fixture
import check_android_native

HERE = Path(__file__).resolve().parent
release = runpy.run_path(str(HERE / "qemu-apk-release.py"))
android, require, tap = release["android"], release["require"], release["tap"]
fraction, contrast, sheet = android["fraction"], android["contrast"], android["SHEET"]
APK = ("https://github.com/TheHelloWorldWriter/HelloWorldToast/releases/download/"
       "v1.4.0/HelloWorldToast-1.4.0-android.apk",
       84_306, "24612974e3b8e3a26e1bbc25760806dbd7b67462fd286e59ff202f9b62d23da2")
SOURCE = "/home/user/Загрузки/Toast.apk"
PACKAGE = "com.thehellomaker.helloworldtoast"
SAVED = f"/home/user/Android/{PACKAGE}.apk"
STATE = f"/home/user/Android/.storage/{PACKAGE}.prs"
EVENTS = ((2, 2), (8, 10))
CARD = (48, 150, 420, 405)
CENTER = (80, 285, 390, 730)
MESSAGE = (90, 833, 322, 977)


def fixtures(args, folder):
    apk, tool = folder / "fixture.apk", folder / "apksig.jar"
    release["materialize"](APK, apk, args.apk, args.download)
    release["materialize"](release["APKSIG"], tool, args.apksig, args.download)
    subprocess.run(["java", "-Xmx96m", "-cp", tool, HERE / "fixtures/VerifyApk.java",
                    apk, "--toast"], cwd=folder, timeout=60, check=True)
    return apk


def visible(frame):
    # The two lines are the trusted caption and the app's own text.
    # Ignore the touch marker at x=340, horizontal edges and thin borders.
    if contrast(frame, CENTER, 44) > 90:
        return False
    left, top, right, bottom = MESSAGE
    rows = []
    for y in range(top, bottom):
        if 4 <= contrast(frame, (left, y, right, y + 1), 46) <= 170:
            if rows and y <= rows[-1][1] + 2:
                rows[-1][1] = y
            else:
                rows.append([y, y])
    text = [first for first, last in rows if 5 <= last - first <= 22]
    return len(text) == 2 and 15 <= text[1] - text[0] <= 32


def events(text, arm):
    if arm:
        arm_fixture.check_native(text)
        rows = [tuple(map(int, match.groups())) for line in text.splitlines()
                if (match := arm_fixture.EVENT.fullmatch(line))]
    else:
        check_android_native.check(text)
        rows = [tuple(map(int, m.groups()[1:4])) for m in check_android_native.ENTRY.finditer(text)]
    require(tuple(row[1:] for row in rows) == EVENTS, f"unexpected launch events {rows}")
    require(rows[0][0] == rows[1][0], "native code changed between constructor and onCreate")
    return rows


def exercise(phone, read, wait, expected, *, arm):
    require(read(SOURCE) == expected, "wrong signed APK")
    before = android["review"](phone, False)
    require(read(SAVED) is None and read(STATE) is None, "changed disk during review")
    tap(phone, 340, 944, 2)
    wait()
    installed = phone.frame("installed", lambda f: fraction(f, before, sheet, 35) > 0.022)
    require(read(SAVED) == expected and not visible(installed), "wrong install state")
    check = arm_fixture.check_native if arm else check_android_native.check
    check(phone.log.read_text(errors="replace"), review_only=True)
    # Capture the transient message immediately instead of waiting for an idle screen.
    phone.tap(340, 944)
    message = phone.frame("message", visible)
    phone.frame("catalog", lambda f: contrast(f, MESSAGE, 46) < 50
                and contrast(f, CARD, 40) > 250 and fraction(f, message, CARD, 35) > 0.012)
    require(read(SOURCE) == read(SAVED) == expected, "APK changed while running")
    require(read(STATE) is None, "message-only activity persisted data")
    rows = events(phone.log.read_text(errors="replace"), arm)
    result = {"target": "arm64" if arm else "x86_64", "code_bytes": rows[0][0],
              "events": [row[1:] for row in rows]}
    (phone.out / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print("TOAST_RELEASE_CHECK", result, flush=True)


def main():
    parser = release["arguments"](__doc__)
    parser.add_argument("--apk", type=Path, help="official unmodified v1.4.0 release")
    parser.add_argument("--apksig", type=Path, help="Android apksig-8.8.2.jar")
    args = release["parse"](parser)
    if not args.download and (args.apk is None or args.apksig is None):
        parser.error("supply --apk and --apksig, or explicitly request --download")
    with tempfile.TemporaryDirectory(prefix="orbita-toast-") as temp:
        folder = Path(temp).resolve()
        apk = fixtures(args, folder)
        if not args.verify_only:
            release["check"](args, folder, apk, name="toast", seed="seed-toast-apk=" + str(apk),
                             runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
