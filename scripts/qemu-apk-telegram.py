#!/usr/bin/env python3
"""Review an exact Telegram X release on a private, offline Orbita phone disk.

The host checks the pinned Android release and its publisher. The guest does
its own read-only inspection. No code from the app is run and no account is used.
This does not check or emulate the separate Telegram Standalone application.
"""

from pathlib import Path
import runpy
import subprocess
import tempfile

import arm_fixture
import gui_fixture


HERE = Path(__file__).resolve().parent
web = runpy.run_path(str(HERE / "qemu-apk-web.py"))
release, android, require = web["release"], web["android"], web["require"]
APK = ("https://github.com/TGX-Android/Telegram-X/releases/download/"
       "v0.29.1.1817/Telegram-X-0.29.1.1817.apk", 47_891_189,
       "28b0cf4008329355f271e4780cbabde30b41938d97df800f1cd0c62226c4f56c")
SOURCE = "/home/user/Загрузки/Telegram-X.apk"
SAVED = "/home/user/Android/org.thunderdog.challegram.apk"


def preview(frame):
    # The launcher artwork and the text must be visible simultaneously.
    # The full-width neutral Back action excludes the normal Install button.
    # This particular launcher is a white plane within a white ring on
    # a dark gradient. The ordinary archive symbol has no white pixels.
    def white(x0, y0, x1, y1):
        return sum(min(frame[i:i + 3]) > 215 for y in range(y0, y1)
                   for i in range(3 * (480 * y + x0), 3 * (480 * y + x1), 3))

    return (white(43, 153, 68, 174) > 130
            and white(33, 139, 81, 149) > 30 and white(33, 177, 81, 187) > 30
            and white(96, 141, 202, 164) > 90 and white(210, 141, 304, 164) < 5
            and android["contrast"](frame, (94, 119, 354, 190), 60) > 250
            and android["contrast"](frame, (22, 830, 438, 914), 65) > 200
            and not web["default_action"](frame, (204, 915, 465, 972)))


def review(phone, read, expected):
    def unchanged():
        require(read(SOURCE) == expected, "source APK changed")
        require(read(SAVED) is None, "unexpected installation")

    unchanged()
    tap = android["tap"]
    difference, area = android["fraction"], android["CARD"]
    home = phone.frame("home")
    tap(phone, 404, 477)
    packages = phone.frame("packages", lambda f: difference(f, home, area) > 0.32)
    tap(phone, 167, 88)
    index = phone.frame("android", lambda f: difference(f, packages, area, 26) > 0.055)
    tap(phone, 155, 194, 2)
    card = phone.frame("telegram-x", lambda f: preview(f) and difference(f, index, area) > 0.07)
    require(read(SAVED) is None, "unexpected installation")
    # Tap the part of Back normally occupied by Install.
    tap(phone, 340, 944, 2)
    phone.frame("back", lambda f: not preview(f) and difference(card, f, area) > 0.07
                and difference(index, f, area) < 0.02)
    unchanged()


def check(args, apk):
    seed = "seed-telegram-x=" + str(apk)
    expected = apk.read_bytes()
    if args.arm:
        with tempfile.TemporaryDirectory(prefix="orbita-telegram-arm-") as tmp:
            root = Path(tmp)
            subprocess.run([args.verifier, seed, root / "phone.img"], check=True, timeout=30)
            with arm_fixture.arm["boot"](args, root, "telegram-x") as base:
                guest = arm_fixture.Guest(args, root, base)
                guest.phone.settle()
                review(guest.phone, guest.read, expected)
                log = base.log.read_text(errors="replace")
                require(log.count("Orbita Phone ARM64 EL1") == 1, "unexpected reset")
                for marker in ("ARM64 panic", "ARM64 fault", "disk error", "incomplete", "flushed=false"):
                    require(marker not in log, "unexpected ARM64 guest error")
                arm_fixture.check_native(log, review_only=True)
        print("ARM64_TELEGRAM_X_VIEW_ONLY_PASS", APK[1], flush=True)
        return

    def exercise(qmp, out, root, verifier):
        phone = android["Phone"](qmp, out, root)
        disk = android["Disk"](root, verifier, source=SOURCE, example=apk, saved=SAVED)
        review(phone, disk.read, expected)
        android["mobile"]["verify_boot"](phone.log.read_text(errors="replace"))
        print("TELEGRAM_X_VIEW_ONLY_PASS", APK[1], flush=True)

    gui_fixture.run(args, exercise, seed=seed, portrait=True, cpus=2)


def main():
    parser = release["arguments"](__doc__)
    parser.add_argument("--apk", type=Path, help="Telegram X v0.29.1.1817 universal APK")
    parser.add_argument("--apksig", type=Path, help="Android apksig-8.8.2.jar")
    args = release["parse"](parser)
    if not args.download and (args.apksig is None or args.apk is None):
        parser.error("supply --apk and --apksig or opt into --download")
    with tempfile.TemporaryDirectory(prefix="orbita-telegram-x-") as tmp:
        folder = Path(tmp).resolve()
        jar, apk = folder / "apksig.jar", folder / "telegram-x.apk"
        release["materialize"](release["APKSIG"], jar, args.apksig, args.download)
        release["materialize"](APK, apk, args.apk, args.download)
        subprocess.run(["java", "-Xmx192m", "-cp", jar, HERE / "fixtures/VerifyStoreApk.java",
                        "telegram-x", apk], cwd=folder, timeout=75, check=True)
        if not args.verify_only:
            check(args, apk)


if __name__ == "__main__":
    main()
