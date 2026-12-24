#!/usr/bin/env python3
"""Exercise a real D8-built APK in the 480x1040 phone or a 1920x1080 desktop.

The only input application is this repository's small open-source Counter.
No external network, Android host or personal phone is involved.
"""
from pathlib import Path
import runpy
import subprocess
import time

from gui_fixture import actions, arguments, changed, gui, run, touch

mobile = runpy.run_path(str(Path(__file__).with_name("qemu-mobile.py")))
Phone = mobile["Phone"]
fraction = mobile["fraction"]
contrast = mobile["contrast"]
EXAMPLE = Path(__file__).resolve().parents[1] / "crates/orbita-apk/tests/counter/Counter.apk"
SOURCE = "/home/user/Загрузки/Counter.apk"
SAVED = "/home/user/Android/dev.orbita.counter.apk"
COUNTER = (190, 460, 290, 516)
CARD = (38, 137, 435, 442)
SHEET = (40, 884, 440, 978)


def require(value, detail):
    if not value:
        raise RuntimeError(detail)


class Disk:
    def __init__(self, root, verifier, source=SOURCE):
        self.root = root
        self.source = source
        self.verifier = verifier

    def read(self, path):
        result = subprocess.run([self.verifier, "read", self.root / "disk.img", path],
                                capture_output=True, timeout=6)
        require(result.returncode in (0, 3), "failed to inspect local OrbitaFS")
        return result.stdout if result.returncode == 0 else None

    def expect(self, installed):
        deadline = time.monotonic() + 45
        wanted = EXAMPLE.read_bytes()
        while time.monotonic() < deadline:
            gui["disk_sync_count"](self.root / "serial.log")
            require(self.read(self.source) == wanted, "source APK changed")
            if self.read(SAVED) == (wanted if installed else None):
                print("verified stored APK" if installed else "verified no installation", flush=True)
                return
            time.sleep(0.35)
        raise TimeoutError("guest did not persist the expected APK state")


def tap(phone, x, y, count=1):
    phone.tap(x, y)
    phone.settle(count)


def review(phone, restored):
    prefix = "restart-" if restored else ""
    home = phone.frame(prefix + "home")
    tap(phone, 404, 477)
    native = phone.frame(prefix + "packages", lambda f: fraction(f, home, CARD) > 0.32)
    tap(phone, 167, 88)  # Android on both the two- and three-tab layouts.
    apps = phone.frame(prefix + "android", lambda f: fraction(f, native, CARD, 26) > 0.055)
    tap(phone, 155, 194, 2)
    return phone.frame(prefix + "review", lambda f: fraction(f, apps, SHEET) > 0.07)


def check_log(phone):
    log = phone.log.read_text(errors="replace")
    require(log.count("UEFI entry reached") == 1, "unexpected reboot")
    require("android offloaded to AP worker" in log, "APK review missed its AP worker")
    require("PANIC:" not in log and "Exception Type" not in log, "guest error")


def install(qmp, out, root, verifier):
    phone = Phone(qmp, out, root)
    disk = Disk(root, verifier)
    before = review(phone, False)
    disk.expect(False)
    tap(phone, 333, 944, 2)  # Only install. onCreate must not run yet.
    installed = phone.frame("installed", lambda f: fraction(f, before, SHEET, 35) > 0.022)
    disk.expect(True)
    tap(phone, 340, 944, 2)  # Explicit Open.
    first = phone.frame("counter-20", lambda f: fraction(f, installed, SHEET) > 0.07
                        and contrast(f, COUNTER, 45) > 90)
    tap(phone, 237, 552)
    plus = phone.frame("counter-27", lambda f: fraction(first, f, COUNTER, 45) > 0.028)
    tap(phone, 238, 616)
    phone.frame("counter-24", lambda f: fraction(plus, f, COUNTER, 45) > 0.026
                and fraction(first, f, COUNTER, 45) > 0.024)
    disk.expect(True)
    check_log(phone)


def restart(qmp, out, root, verifier):
    phone = Phone(qmp, out, root)
    disk = Disk(root, verifier)
    disk.expect(True)
    installed = review(phone, True)
    tap(phone, 340, 944, 2)
    first = gui["read_ppm"](out / "counter-20.ppm")[2]
    phone.frame("restart-counter", lambda f: fraction(f, installed, SHEET) > 0.07
                and fraction(first, f, COUNTER, 40) < 0.01)
    tap(phone, 36, 90)  # Leave the Activity.
    tap(phone, 155, 194, 2)
    tap(phone, 188, 944)  # Review removal.
    phone.frame("remove", lambda f: fraction(f, installed, SHEET, 40) > 0.15)
    disk.expect(True)
    tap(phone, 334, 944, 2)
    disk.expect(False)
    phone.frame("removed")
    check_log(phone)
    print("ANDROID_COUNTER_REBOOT_PASS", flush=True)


def desktop(qmp, out, root, verifier):
    disk = Disk(root, verifier, source="/home/user/counter.apk")
    serial = root / "serial.log"
    key, command, capture, persisted = actions(qmp, out, root, verifier, "desktop")
    gui["wait_ready"](serial, "software", 110)
    key("ctrl", "alt", "t")
    gui["wait_for_gui_cycles"](serial, 2)
    command("android inspect counter.apk > info")
    info = persisted("info")
    require(b"dev.orbita.counter 1.0" in info and b"signature unverified" in info,
            "terminal returned no manifest or omitted the signature warning")
    command("android install counter.apk")
    gui["wait_for_gui_cycles"](serial, 2)
    review = capture("review")
    disk.expect(False)
    touch(qmp, 1024, 755)
    disk.expect(True)
    installed = capture("installed")
    require(changed(review, installed, (762, 731, 1236, 783)) > 0.02, "Open missing")
    touch(qmp, 1024, 755)
    first = capture("counter-20")
    number = (880, 489, 984, 546)
    touch(qmp, 937, 584)
    plus = capture("counter-27")
    require(changed(first, plus, number) > 0.023, "DEX add handler missing")
    touch(qmp, 937, 646)
    minus = capture("counter-24")
    require(changed(plus, minus, number) > 0.023, "DEX subtract handler missing")
    key("ctrl", "w")
    gui["wait_for_gui_cycles"](serial, 2)
    command("android list > installed")
    require(persisted("installed").strip() == b"dev.orbita.counter",
            "installed package list mismatch")
    command("android remove dev.orbita.counter")
    gui["wait_for_gui_cycles"](serial, 2)
    capture("remove")
    disk.expect(True)
    touch(qmp, 1024, 755)
    disk.expect(False)
    capture("removed")
    log = serial.read_text(errors="replace")
    require(log.count("UEFI entry reached") == 1 and "android offloaded to AP worker" in log,
            "missing single boot or AP dispatch")
    print("ANDROID_COUNTER_DESKTOP_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--desktop", action="store_true", help="exercise shell commands on GOP")
    args = parser.parse_args()
    if args.desktop:
        run(args, desktop, cpus=2, seed="seed-android-desktop")
    else:
        run(args, install, cpus=2, portrait=True, seed="seed-android", reboot=restart)
