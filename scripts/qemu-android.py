#!/usr/bin/env python3
"""Exercise a real D8-built APK in the 480x1040 phone or a 1920x1080 desktop.

Both input applications come from this repository's Android examples.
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
INTEGER = EXAMPLE.parent.parent / "calculator/Integer.apk"
SOURCE = "/home/user/Загрузки/Counter.apk"
SAVED = "/home/user/Android/dev.orbita.counter.apk"
COUNTER = (190, 460, 290, 516)
CARD = (38, 137, 435, 442)
SHEET = (40, 884, 440, 978)


def require(value, detail):
    if not value:
        raise RuntimeError(detail)


class Disk:
    def __init__(self, root, verifier, source=SOURCE, *, example=EXAMPLE, saved=SAVED):
        self.root = root
        self.source = source
        self.example = example
        self.saved = saved
        self.verifier = verifier

    def read(self, path):
        result = subprocess.run([self.verifier, "read", self.root / "disk.img", path],
                                capture_output=True, timeout=6)
        require(result.returncode in (0, 3), "failed to inspect local OrbitaFS")
        return result.stdout if result.returncode == 0 else None

    def expect(self, installed):
        deadline = time.monotonic() + 45
        wanted = self.example.read_bytes()
        while time.monotonic() < deadline:
            gui["disk_sync_count"](self.root / "serial.log")
            require(self.read(self.source) == wanted, "source APK changed")
            if self.read(self.saved) == (wanted if installed else None):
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


def calculator(qmp, out, root, verifier, *, desktop):
    """Install through the normal review and verify transitions of the real DEX display."""
    source = "/home/user/integer.apk" if desktop else "/home/user/Загрузки/Integer.apk"
    disk = Disk(root, verifier, source, example=INTEGER, saved="/home/user/Android/dev.orbita.calculator.apk")
    serial = root / "serial.log"
    if desktop:
        key, command, snap, persisted = actions(qmp, out, root, verifier, "integer")
        gui["wait_ready"](serial, "software", 120)
        key("ctrl", "alt", "t")
        gui["wait_for_gui_cycles"](serial, 2)
        command("android inspect integer.apk > info")
        info = persisted("info")
        require(b"dev.orbita.calculator" in info and b"signature unverified" in info,
                "missing package name or unverified signature")
        command("android install integer.apk")
        gui["wait_for_gui_cycles"](serial, 2)
        snap("review")
        approve = lambda: touch(qmp, 1024, 755)
        delta = changed
        def click(x, y):
            touch(qmp, x, y)
            gui["wait_for_gui_cycles"](serial, 1)
    else:
        phone = Phone(qmp, out, root)
        review(phone, False)
        approve = lambda: tap(phone, 340, 944, 2)
        snap = lambda name: phone.frame("integer-" + name)
        center_x, center_y = 240, 522
        delta = fraction
        click = lambda x, y: tap(phone, x, y)
    disk.expect(False)
    approve()
    disk.expect(True)
    snap("installed")
    approve()
    if desktop:
        # The ordinary package window scrolls long Android layouts. Maximize
        # after opening so the first and last key rows are visible together.
        gui["wait_for_gui_cycles"](serial, 2)
        key("f11")
        gui["wait_for_gui_cycles"](serial, 2)
        center_x, center_y = 960, 589
    zero = snap("zero")
    display = (center_x - 48, center_y - 169, center_x + 48, center_y - 111)
    hint = (center_x - 54, center_y - 209, center_x + 54, center_y - 178)

    def press(column, row):
        # Four equal-weight Android buttons, three in the last row.
        dx = (column - 1) * 132 if row == 4 else round((column - 1.5) * 99)
        click(center_x + dx, center_y - 74 + row * 64)

    press(2, 2)  # 6
    six = snap("six")
    require(delta(six, zero, display) > 0.012, "display did not accept a digit")
    press(3, 1)  # multiply
    press(0, 1)  # 7
    seven = snap("seven")
    require(delta(seven, six, display) > 0.02, "second operand not accepted")
    press(2, 4)  # equals
    result = snap("result")
    require(delta(result, seven, display) > 0.04 and delta(result, zero, display) > 0.04,
            "product was not displayed")
    press(3, 0)  # divide
    press(0, 4)  # 0
    press(2, 4)  # equals
    error = snap("division")
    require(delta(error, zero, display) < 0.008 and delta(error, result, hint) > 0.005,
            "division by zero did not reset the display and change the hint")
    press(0, 0)  # AC
    reset = snap("clear")
    require(delta(reset, zero, hint) < 0.008, "AC did not restore the initial resource")
    disk.expect(True)
    log = serial.read_text(errors="replace")
    require(log.count("UEFI entry reached") == 1 and "android offloaded to AP worker" in log
            and "PANIC:" not in log and "Exception Type" not in log,
            "missing AP worker or abnormal boot")
    print("ANDROID_INTEGER_RESOURCES_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    parser.add_argument("--desktop", action="store_true", help="exercise shell commands on GOP")
    parser.add_argument("--calculator", action="store_true", help="exercise AAPT2 XML and Integer")
    args = parser.parse_args()
    if args.calculator:
        seed = "seed-calculator-desktop" if args.desktop else "seed-calculator"
        run(args, lambda *ctx: calculator(*ctx, desktop=args.desktop), cpus=2,
            portrait=not args.desktop, seed=seed)
    elif args.desktop:
        run(args, desktop, cpus=2, seed="seed-android-desktop")
    else:
        run(args, install, cpus=2, portrait=True, seed="seed-android", reboot=restart)
