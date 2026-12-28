#!/usr/bin/env python3
"""Download a signed APK and test its camera permission in Orbita Phone.

The server serves one repository fixture. The VirtIO sensor responds only
with frames from the repository's Spiral clip. No host camera is opened.
"""
from http.server import ThreadingHTTPServer
from io import BytesIO
from pathlib import Path
import runpy
import socket
import subprocess
import tempfile
import threading

import arm_fixture
import gui_fixture
from orbita_disk import create

HERE = Path(__file__).resolve().parent
web = runpy.run_path(str(HERE / "qemu-apk-web.py"))
android, tap, require = web["android"], web["tap"], web["require"]
fraction, primary = web["fraction"], web["default_action"]
apk = HERE.parent / "crates/orbita-apk/tests/camera/Camera.apk"
saved = "/home/user/Android/dev.orbita.camera.apk"
action = (204, 915, 465, 972)
app_area = (42, 300, 438, 738)
bottom = (225, 862, 458, 988)


def rgb(frame, x, y):
    start = 3 * (480 * y + x)
    return frame[start:start + 3]


def band(rows):
    best = []
    current = []
    for y in rows:
        if current and current[-1] + 1 != y:
            current = []
        current.append(y)
        if len(current) > len(best):
            best = current
    return best


def app_button(frame):
    """The one DEX button has a tinted, full-width background."""
    def tinted(y):
        r, g, b = rgb(frame, 92, y)
        return b > g + 14 and b > r + 25 and 42 <= b < 110
    rows = band(y for y in range(326, 540) if tinted(y))
    require(28 <= len(rows) <= 85, f"could not locate the app button: {len(rows)}")
    return rows[len(rows) // 2]


def confirm_y(frame):
    def primary_row(y):
        r, g, b = rgb(frame, 399, y)
        return b > 170 and b > g + 40 and b > r + 65
    rows = band(y for y in range(860, 990) if primary_row(y))
    require(len(rows) >= 30, "no enabled permission action")
    return rows[len(rows) // 2]


def verify_image(frame, expected):
    """Compare the actual guest scanout with the stable virtual sensor."""
    from PIL import Image, ImageChops, ImageStat

    def picture(x, y):
        r, _, b = rgb(frame, x, y)
        return b >= 100 and b - r >= 62
    rows = band(y for y in range(438, 897) if picture(130, y))
    require(len(rows) >= 165, "missing sensor pixels")
    y = rows[len(rows) // 4]
    columns = band(x for x in range(10, 470) if picture(x, y))
    require(len(columns) >= 290, "incomplete sensor image")
    rect = (columns[0], rows[0], columns[-1] + 1, rows[-1] + 1)
    shot = Image.frombytes("RGB", (480, 1040), frame).crop(rect)
    with Image.open(BytesIO(expected)) as image:
        target = image.convert("RGB")
    delta = ImageChops.difference(target, shot.resize(target.size))
    error = max(ImageStat.Stat(delta).mean)
    print(f"sensor image {rect}, maximum channel mean difference {error:.2f}", flush=True)
    require(error < 9., "displayed photo did not match the sensor input")


def install(phone, site, read, expect, key, line, *, arm):
    downloaded = web["download"](phone, site, read, expect, key, line, False)
    reviewed = phone.frame("review", lambda f: fraction(f, downloaded, android["SHEET"]) > 0.07
                           and primary(f, action))
    require(read(site.installed) is None, "review must not install an application")
    tap(phone, 340, 944, 2)
    expect(site.installed, site.body)
    installed = phone.frame("installed", lambda f: fraction(f, reviewed, android["SHEET"], 35) > 0.022)
    if arm:
        arm_fixture.check_native(phone.log.read_text(errors="replace"), review_only=True)
    return installed


def take_photo(phone, source, retry, *, before_delivery=None):
    """Allow capture, check the review and release only the accepted thumbnail."""
    tap(phone, 350, confirm_y(retry), 3)
    source.wait(3, phone.log)
    phone.settle(4)
    live = phone.frame("live", lambda f: primary(f, bottom)
                       and fraction(f, retry, (80, 520, 403, 793), 35) > 0.35)
    tap(phone, 350, confirm_y(live), 3)
    review = phone.frame("confirm", lambda f: primary(f, bottom)
                         and fraction(f, live, (72, 293, 442, 488), 35) > 0.014)
    count = len(source.requests)
    verify_image(review, source.images[12])
    if before_delivery:
        before_delivery()
    tap(phone, 350, confirm_y(review), 4)
    return count


def exercise(phone, site, source, read, expect, key, line, *, arm=False):
    installed = install(phone, site, read, expect, key, line, arm=arm)
    tap(phone, 340, 944, 4)
    opened = phone.frame("app", lambda f: not primary(f, action)
                         and fraction(f, installed, app_area, 25) > 0.08)
    y = app_button(opened)
    tap(phone, 236, y, 3)
    prompt = phone.frame("permission", lambda f: primary(f, bottom))
    require(not source.requests, "the sensor was accessed before consent")
    tap(phone, 130, confirm_y(prompt), 3)
    denied = phone.frame("denied", lambda f: not primary(f, bottom)
                         and fraction(f, opened, (42, y - 90, 438, y - 23), 30) > 0.01)
    require(not source.requests, "camera activated after denial")
    tap(phone, 236, app_button(denied), 3)
    retry = phone.frame("retry", lambda f: primary(f, bottom))
    require(not source.requests, "camera activated while asking again")
    count = take_photo(phone, source, retry)
    result = phone.frame("result", lambda f: not primary(f, bottom)
                         and fraction(f, opened, app_area, 42) > 0.22)
    verify_image(result, source.images[12])
    require(count == len(source.requests) and not source.error, "capture continued after shutter")
    require(read(saved) == read(web["source"]) == site.body, "app changed")
    require(site.requests == [site.endpoint], "unexpected network requests")
    log = phone.log.read_text(errors="replace")
    if arm:
        require(log.count("Orbita Phone ARM64 EL1") == 1, "unexpected ARM64 reset")
        require("ARM64 camera connected=true" in log, "no ARM64 camera device")
        for marker in ("ARM64 panic", "ARM64 fault", "disk error", "incomplete", "flushed=false"):
            require(marker not in log, "unexpected ARM64 guest error")
        arm_fixture.check_native(log)
        print(f"ARM64_APK_CAMERA_PASS ({count} camera requests)", flush=True)
        return
    require("virtual camera connected=true" in log and "photo offloaded to AP worker" in log,
            "missing emulated camera or worker")
    android["check_log"](phone)
    print(f"X86_64_APK_CAMERA_PASS ({count} camera requests)", flush=True)


def run(args, *, package=apk, installed=saved, runner=exercise, seed=None):
    camera = runpy.run_path(str(HERE / "qemu-camera.py"))
    with (ThreadingHTTPServer(("127.0.0.1", 0), web["Download"]) as site,
          tempfile.TemporaryDirectory() as folder,
          socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as listener):
        name = package.stem.lower()
        site.body, site.endpoint, site.installed = package.read_bytes(), f"/{name}.apk", installed
        site.delivered, site.requests = threading.Event(), []
        path = Path(folder) / "camera.sock"
        listener.bind(str(path))
        listener.listen(1)
        listener.settimeout(30)
        source = camera["Source"]()

        def guest(qmp, out, root, verifier):
            phone = android["Phone"](qmp, out, root)
            read = android["Disk"](root, verifier).read
            key, line, _, check = gui_fixture.actions(qmp, out, root, verifier, "postcard")
            runner(phone, site, source, read,
                   lambda name, data: check(name.removeprefix("/home/user/"), data), key, line)

        sensor = threading.Thread(target=source.serve, args=(listener,), daemon=True)
        host = threading.Thread(target=site.serve_forever, daemon=True)
        sensor.start()
        host.start()
        try:
            controller = "virtio-serial-device" if args.arm else "virtio-serial-pci"
            devices = (
                "-device", f"{controller},id=handset,max_ports=4",
                "-chardev", f"socket,id=cam,path={path},server=off",
                "-device", "virtserialport,bus=handset.0,nr=3,name=org.orbita.camera.v1,chardev=cam",
            )
            if args.arm:
                root = Path(folder)
                if seed:
                    subprocess.run([args.verifier.resolve(), seed, root / "phone.img"],
                                   check=True, timeout=15)
                else:
                    create(root / "phone.img", 32)
                with arm_fixture.arm["boot"](args, root, f"apk-{name}", site, devices) as base:
                    handset = arm_fixture.Guest(args, root, base)
                    base.wait_for("ARM64 DHCP bound")
                    base.wait_for("ARM64 camera connected=true")
                    handset.phone.settle()
                    runner(handset.phone, site, source, handset.read,
                           lambda name, data: handset.expect(name, lambda got: got == data),
                           handset.key, handset.line, arm=True)
            else:
                gui_fixture.run(args, guest, seed=seed, network=True,
                                portrait=True, cpus=2, devices=devices)
        finally:
            site.shutdown()
            sensor.join(timeout=3)
            host.join(timeout=3)


if __name__ == "__main__":
    run(web["release"]["parse"](web["release"]["phone_arguments"](__doc__)))
