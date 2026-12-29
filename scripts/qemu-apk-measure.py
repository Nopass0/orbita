#!/usr/bin/env python3
"""Install Measure, Blocks or PngInfo offline and check its report against a selected PNG."""
from functools import partial
import hashlib
import json
from pathlib import Path
import runpy
import tempfile
import time

import arm_fixture
import check_android_native

HERE = Path(__file__).resolve().parent
release = runpy.run_path(str(HERE / "qemu-apk-release.py"))
content = runpy.run_path(str(HERE / "qemu-apk-content.py"))
android, require, tap = release["android"], release["require"], release["tap"]
fraction, SHEET = android["fraction"], android["SHEET"]
APK = HERE.parent / "crates/orbita-apk/tests/measure/Measure.apk"
SOURCE = "/home/user/Загрузки/Measure.apk"
SAVED = "/home/user/Android/dev.orbita.measure.apk"
REPORT = "/home/user/Android/.storage/dev.orbita.measure.prs"
BLOCKS_APK = HERE.parent / "crates/orbita-apk/tests/blocks/Blocks.apk"
BLOCKS_SOURCE = "/home/user/Загрузки/Blocks.apk"
BLOCKS_SAVED = "/home/user/Android/dev.orbita.blocks.apk"
BLOCKS_REPORT = "/home/user/Android/.storage/dev.orbita.blocks.prs"
PNG_APK = HERE.parent / "crates/orbita-apk/tests/pnginfo/PngInfo.apk"
PNG_SOURCE = "/home/user/Загрузки/PngInfo.apk"
PNG_SAVED = "/home/user/Android/dev.orbita.pnginfo.apk"
PNG_REPORT = "/home/user/Android/.storage/dev.orbita.pnginfo.prs"
PHOTO, INPUT = content["fixtures"][0]
# Service sites and DEX operation counts for the checked D8 branches below.
# Constructor, onCreate, two pairs of onClick/onActivityResult and Save.
EVENTS = ((2, 2), (17, 22), (11, 15), (7, 14), (11, 15), (63, 82), (23, 34))
BLOCK_EVENTS = ((20, 28), (17, 22), (11, 15), (7, 14), (11, 15), (106, 160), (23, 34))
PNG_EVENTS = ((19, 24), (17, 22), (11, 15), (7, 14), (11, 15), (107, 179), (23, 34))


def png_sample(png):
    require(len(png) >= 33 and png[:16] == b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR",
            "missing PNG header")
    depth, kind = png[24:26]
    allowed = {0: (1, 2, 4, 8, 16), 2: (8, 16), 3: (1, 2, 4, 8), 4: (8, 16), 6: (8, 16)}
    require(depth in allowed.get(kind, ()), "invalid PNG colour type or bit depth")
    mode = {0: "Grayscale", 2: "RGB", 3: "Indexed", 4: "Grayscale", 6: "RGB"}[kind]
    alpha = "Alpha channel" if kind & 4 else "No alpha channel"
    return mode, depth, kind, alpha


def blocks_for(n, unit):
    return (n + unit - 1) // unit


def record(apk, count, *, blocks=False, png=None):
    if png is not None:
        package, name = b"dev.orbita.pnginfo", b"png-info.txt"
        mode, depth, kind, alpha = png_sample(png)
        value = f"{mode}\nDepth {depth}\nType {kind}\n{alpha}\n".encode()
    elif blocks:
        package, name = b"dev.orbita.blocks", b"blocks.txt"
        value = (f"{count} bytes\n4 KiB: {blocks_for(count, 4096)}\n"
                 f"64 KiB: {blocks_for(count, 65536)}\n").encode()
    else:
        # The app computes microseconds with 64-bit products. Independently,
        # 128,000 bits per second corresponds to 16 bytes per millisecond.
        package, name = b"dev.orbita.measure", b"size.txt"
        value = f"{count} bytes\n{(count + 15) // 16} ms at 128 kb/s\n".encode()
    return (b"ORBPREF\x02" + bytes([len(package)]) + package
            + hashlib.sha256(apk).digest() + bytes([0, 1, len(name)]) + name
            + bytes([1]) + len(value).to_bytes(2, "little") + value)


def events(text, arm, *, blocks=False, png_info=False):
    if arm:
        arm_fixture.check_native(text)
        rows = [tuple(map(int, event.groups())) for line in text.splitlines()
                if (event := arm_fixture.EVENT.fullmatch(line))]
    else:
        check_android_native.check(text)
        rows = [tuple(map(int, m.groups()[1:4])) for m in check_android_native.ENTRY.finditer(text)]
    expected = PNG_EVENTS if png_info else BLOCK_EVENTS if blocks else EVENTS
    require(tuple(row[1:] for row in rows) == expected, f"wrong native file events {rows}")
    require(len({row[0] for row in rows}) == 1, "native code size changed")
    return rows


def exercise(phone, read, wait, expected, *, arm, blocks=False, png_info=False):
    if png_info:
        title, source, saved, report = "png_info", PNG_SOURCE, PNG_SAVED, PNG_REPORT
    elif blocks:
        title, source, saved, report = "blocks", BLOCKS_SOURCE, BLOCKS_SAVED, BLOCKS_REPORT
    else:
        title, source, saved, report = "measure", SOURCE, SAVED, REPORT
    png = INPUT.read_bytes()
    require(read(source) == expected and read(PHOTO) == png, "wrong offline inputs")
    before = android["review"](phone, False)
    require(read(saved) is None and read(report) is None, "changed disk before approval")
    tap(phone, 340, 944, 2)
    wait()
    installed = phone.frame("installed", lambda f: fraction(f, before, SHEET, 35) > 0.022)
    require(read(saved) == expected, "installed APK differs")
    check = arm_fixture.check_native if arm else check_android_native.check
    check(phone.log.read_text(errors="replace"), review_only=True)
    tap(phone, 340, 944, 3)
    choices = content["choices"]
    opened = phone.frame(title, lambda f: len(choices(f)) == 2
                         and fraction(f, installed, SHEET) > 0.07
                         and not content["primary"](f, content["action"]))
    cancelled = content["choose"](phone, opened, "cancelled", False, False)
    require(read(report) is None, "saved a report on cancellation")
    selected = content["choose"](phone, cancelled, "confirmed", False, True)
    require(read(report) is None, "saved without a Save tap")
    first, second = choices(selected)
    tap(phone, 235, second, 3)
    phone.frame("saved", lambda f: len(choices(f)) == 2 and
                fraction(f, selected, (62, first - 90, 418, first - 27), 25) > 0.003)
    wanted = record(expected, len(png), blocks=blocks, png=png if png_info else None)
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        actual = read(report)
        if actual is not None:
            require(actual == wanted, "report differs from selected file")
            break
        phone.settle()
    else:
        raise TimeoutError("missing report in private app storage")
    require(read(saved) == read(source) == expected, "APK changed while open")
    require(read(PHOTO) == png, "PNG changed while open")
    rows = events(phone.log.read_text(errors="replace"), arm, blocks=blocks, png_info=png_info)
    result = {"target": "arm64" if arm else "x86_64", "bytes": len(png),
              "code_bytes": rows[0][0], "events": [row[1:] for row in rows]}
    if png_info:
        mode, depth, kind, alpha = png_sample(png)
        result.update(mode=mode, bit_depth=depth, color_type=kind, channel=alpha)
    elif blocks:
        result.update(blocks_4k=blocks_for(len(png), 4096), blocks_64k=blocks_for(len(png), 65536))
    else:
        result["milliseconds"] = (len(png) + 15) // 16
    (phone.out / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(f"{title.upper()}_CHECK", result, flush=True)


def main():
    parser = release["phone_arguments"](__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--blocks", action="store_true", help="check the two-DEX Blocks APK")
    mode.add_argument("--png-info", action="store_true", help="check colour type and bit depth")
    args = release["parse"](parser)
    with tempfile.TemporaryDirectory(prefix="orbita-measure-") as temp:
        if args.png_info:
            release["check"](args, Path(temp).resolve(), PNG_APK,
                             name="android_png_info", seed="seed-android-png-info",
                             runner=partial(exercise, arm=args.arm, png_info=True),
                             source=PNG_SOURCE, saved=PNG_SAVED)
            return
        if args.blocks:
            release["check"](args, Path(temp).resolve(), BLOCKS_APK,
                             name="android_blocks", seed="seed-android-blocks",
                             runner=partial(exercise, arm=args.arm, blocks=True),
                             source=BLOCKS_SOURCE, saved=BLOCKS_SAVED)
            return
        release["check"](args, Path(temp).resolve(), APK,
                         name="android_measure", seed="seed-android-measure",
                         runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
