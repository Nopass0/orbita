#!/usr/bin/env python3
"""Exercise ACTION_GET_CONTENT in a fresh Orbita Phone guest.

Only the selected signed fixture is served over a loopback-only HTTP
server. The temporary disk is seeded with a PNG and an AVI.
No host photos or videos are used.
"""
from http.server import ThreadingHTTPServer
from pathlib import Path
import runpy
import threading

import gui_fixture

HERE = Path(__file__).resolve().parent
web = runpy.run_path(str(HERE / "qemu-apk-web.py"))
android, tap, require = web["android"], web["tap"], web["require"]
fraction, primary = web["fraction"], web["default_action"]
tests = HERE.parent / "crates/orbita-apk/tests"
fixtures = (
    ("/home/user/Изображения/Glacier.png", HERE.parent / "assets/wallpapers/glacier-arc.png"),
    ("/home/user/Видео/Spiral.avi", HERE.parent / "crates/orbita-ui/src/apps/video/spiral.avi"),
)
action = (204, 915, 465, 972)
confirmation = (228, 572, 457, 712)
item = (36, 226, 435, 322)


def bands(frame, x, start, end, test):
    rows = []
    for y in range(start, end):
        i = 3 * (480 * y + x)
        if test(*frame[i:i + 3]):
            if not rows or rows[-1][-1] + 1 != y:
                rows.append([])
            rows[-1].append(y)
    return [row[len(row) // 2] for row in rows if 28 <= len(row) <= 85]


def choices(frame, preview=False):
    return bands(frame, 92, 312 if preview else 375, 550 if preview else 748,
                 lambda r, g, b: b > g + 14 and b > r + 25 and 42 <= b < 110)


def choose(phone, before, name, alternate, confirm, preview=False):
    buttons = choices(before, preview)
    index = int(alternate)
    require(len(buttons) in (2, 3) and 0 <= index < len(buttons), "missing attachment button")
    first = buttons[0]
    tap(phone, 235, buttons[index], 3)
    picker = phone.frame(name + "-picker", lambda f: not choices(f, preview)
                         and android["contrast"](f, item, 45) > 130)
    tap(phone, 196, 277, 3)
    dialog = phone.frame(name + "-confirm", lambda f: primary(f, confirmation)
                         and fraction(f, picker, (60, 385, 420, 600), 28) > 0.02)
    rows = bands(dialog, 399, 572, 712, lambda r, g, b: b > 170 and b > g + 40 and b > r + 65)
    require(len(rows) == 1, "no distinct confirmation control")
    tap(phone, 352 if confirm else 126, rows[0], 3)
    label = (62, first - 135, 418, first - 30)
    return phone.frame(name, lambda f: len(choices(f, preview)) == len(buttons)
                       and (preview or not primary(f, confirmation))
                       and fraction(f, before, label, 35) > 0.01)


def check_picture(frame):
    # The two dispatch paths must really show the same source photo.
    # The XML view is 192dp high and reserves its width for aspect fitting.
    from PIL import Image, ImageChops, ImageStat

    with Image.open(fixtures[0][1]) as source:
        expected = source.convert("RGB").resize((341, 192))
    image = Image.frombytes("RGB", (480, 1040), frame)
    def error(top):
        actual = image.crop((69, top, 410, top + 192))
        return max(ImageStat.Stat(ImageChops.difference(expected, actual)).mean)
    delta, y = min((error(top), top) for top in range(460, 633))
    print(f"matched 960x540 picture at y={y}, max channel mean difference {delta:.2f}", flush=True)
    require(delta < 9., "guest did not display the selected photo")


def exercise(phone, site, read, expect, key, line):
    saved = site.installed
    preview = site.preview
    for path, source in fixtures:
        require(read(path) == source.read_bytes(), "invalid initial media fixture")
    downloaded = web["download"](phone, site, read, expect, key, line, False)
    reviewed = phone.frame("review", lambda f: fraction(f, downloaded, android["SHEET"]) > 0.07
                           and primary(f, action))
    require(read(saved) is None, "review already installed a package")
    tap(phone, 340, 944, 2)
    expect(saved, site.body)
    installed = phone.frame("installed", lambda f: fraction(f, reviewed, android["SHEET"], 35) > 0.022)
    tap(phone, 340, 944, 4)
    count = 2 if preview else 3
    opened = phone.frame("app", lambda f: len(choices(f, preview)) == count and not primary(f, action))
    if preview:
        direct = choose(phone, opened, "uri", False, True, True)
        check_picture(direct)
        bitmap = choose(phone, direct, "bitmap", True, True, True)
        check_picture(bitmap)
    else:
        cancelled = choose(phone, opened, "cancelled", False, False)
        photo = choose(phone, cancelled, "photo", False, True)
        movie = choose(phone, photo, "movie", True, True)
        first = choices(movie)[0]
        prefix = (62, first - 69, 418, first - 30)
        require(fraction(movie, photo, prefix, 25) > 0.008, "expected different stream prefixes")
    for path, source in fixtures:
        require(read(path) == source.read_bytes(), "media changed after delivery")
    require(read(saved) == read(web["source"]) == site.body, "app changed")
    require(site.requests == [site.endpoint], "unexpected network requests")
    android["check_log"](phone)
    if preview:
        print("X86_64_APK_BITMAP_FACTORY_PASS", flush=True)
    print("X86_64_APK_GET_CONTENT_PASS", flush=True)


def run(args):
    with ThreadingHTTPServer(("127.0.0.1", 0), web["Download"]) as site:
        site.preview = args.preview
        package, name = ("preview", "Preview") if args.preview else ("attach", "Attachment")
        site.body = (tests / package / (name + ".apk")).read_bytes()
        site.endpoint = f"/{package}.apk"
        site.installed = f"/home/user/Android/dev.orbita.{package}.apk"
        site.delivered, site.requests = threading.Event(), []

        def guest(qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            read = android["Disk"](root, verifier).read
            key, line, _, check = gui_fixture.actions(qmp, out, root, verifier, "attachment")
            exercise(phone, site, read, lambda name, data: check(name.removeprefix("/home/user/"), data),
                     key, line)

        host = threading.Thread(target=site.serve_forever, daemon=True)
        host.start()
        try:
            gui_fixture.run(args, guest, seed="seed-apk-media", network=True, portrait=True, cpus=2)
        finally:
            site.shutdown()
            host.join(timeout=3)


if __name__ == "__main__":
    parser = gui_fixture.arguments(__doc__)
    parser.add_argument("--preview", action="store_true",
                        help="also check ImageView.setImageURI and BitmapFactory.decodeStream")
    run(parser.parse_args())
