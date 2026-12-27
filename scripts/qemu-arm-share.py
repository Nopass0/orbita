#!/usr/bin/env python3
"""Use a long press and a system recipient picker to send a PNG into a running APK.

The ARM guest has one temporary disk and no network. The test enables Developer
in its fresh profile only to open the package reviewer and file browser.
"""
from pathlib import Path
import runpy
import subprocess
import tempfile

from arm_fixture import Guest, arm, arguments, check_native, parse, require

example = runpy.run_path(str(Path(__file__).with_name("qemu-android-drop.py")))
fraction = arm["fraction"]
tap = example["android"]["tap"]
APK = example["APK"]
IMAGE = example["IMAGE"]
SOURCE = example["SOURCE"]
INSTALLED = "/home/user/Android/dev.orbita.inspector.apk"
BODY = (16, 164, 464, 778)
MENU = (72, 187, 320, 559)
PICKER = (48, 839, 432, 1012)
SHEET = (33, 441, 447, 672)


def run(args, root):
    subprocess.run([args.verifier, "seed-android-drop", root / "phone.img"],
                   check=True, timeout=10)
    with arm["boot"](args, root, "share") as base:
        guest = Guest(args, root, base)
        phone = guest.phone
        phone.settle()
        arm["mobile"]["developer_page"](phone, enable=True, prefix="share-")
        tap(phone, 175, 298)
        phone.frame("terminal")
        guest.line("android install inspector.apk")
        phone.settle(2)
        phone.frame("install")
        require(guest.read(INSTALLED) is None, "installed without consent")
        tap(phone, 340, 944, 2)
        guest.expect(INSTALLED, lambda data: data == APK.read_bytes())
        phone.frame("installed")
        check_native(base.log.read_text(errors="replace"), review_only=True)
        tap(phone, 340, 944, 2)
        ready = phone.frame("waiting")
        if args.ocr:
            example["check_words"]((480, 1040, ready), ["Waiting for one file"], area=BODY)
        guest.key("ctrl", "alt", "t")
        phone.settle(2)
        guest.line("open files /home/user/drop")
        phone.settle(2)
        files = phone.frame("files")
        require(guest.read(SOURCE) == IMAGE.read_bytes(), "source is missing")
        phone.move(68, 186)
        phone.button(True)
        menu = phone.frame("menu", lambda f: fraction(f, files, MENU) > .05)
        phone.button(False)
        phone.settle()
        tap(phone, 189, 399, 2)
        picker = phone.frame("recipient", lambda f: fraction(f, menu, PICKER) > .05)
        tap(phone, 239, 968, 2)
        offer = phone.frame("consent", lambda f: fraction(f, picker, SHEET) > .05)
        tap(phone, 350, 628, 3)
        result = phone.frame("received", lambda f: fraction(f, offer, SHEET) > .035)
        require(fraction(ready, result, BODY) > .001, "DEX UI unchanged")
        if args.ocr:
            example["check_words"]((480, 1040, result),
                                   ["PNG prefix", str(IMAGE.stat().st_size), "image/png"],
                                   area=BODY)
        require(guest.read(SOURCE) == IMAGE.read_bytes(), "source changed during transfer")
        require(guest.read(INSTALLED) == APK.read_bytes(), "APK changed during transfer")
        log = base.log.read_text(errors="replace")
        check_native(log, require_compute=False)
        require(log.count("Orbita Phone ARM64 EL1") == 1, "unexpected reset")
        for marker in ("ARM64 panic", "ARM64 fault", "disk error", "incomplete", "flushed=false"):
            require(marker not in log, "unexpected ARM64 guest error")
    print("ARM64_SHARE_APK_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--ocr", action="store_true",
                        help="require Tesseract and verify all DEX response strings")
    args = parse(parser)
    with tempfile.TemporaryDirectory(prefix="orbita-arm-share-") as tmp:
        run(args, Path(tmp))
