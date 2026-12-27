#!/usr/bin/env python3
"""Exercise APK and Java examples and the x86 launch guard on ARM64.

Each example starts with a new isolated OrbitaFS volume. Only fixtures from
this repository are supplied to the guest. No network device is attached.
"""
from pathlib import Path
import runpy
import subprocess
import tempfile

from arm_fixture import Guest, arm, arguments, check_native, parse, require
from gui_fixture import gui

android = runpy.run_path(str(Path(__file__).with_name("qemu-android.py")))
fraction, tap = arm["fraction"], android["tap"]
CARD = (23, 137, 443, 354)


def activity(guest, suite):
    phone = guest.phone
    words = suite == "words"
    source = android["WORDS" if words else "INTEGER"]
    original = "/home/user/Загрузки/" + source.name
    installed = f"/home/user/Android/dev.orbita.{suite}.apk"
    expected = source.read_bytes()
    require(guest.read(original) == expected, "expected the original APK")
    android["review"](phone, False)
    require(guest.read(installed) is None, "installed without approval")
    tap(phone, 340, 944, 2)
    guest.expect(installed, lambda data: data == expected)
    phone.frame(suite + "-installed")
    check_native(guest.phone.log.read_text(errors="replace"), review_only=True)
    tap(phone, 340, 944, 2)

    def capture(name):
        return phone.frame(suite + "-" + name)

    def click(x, y):
        tap(phone, x, y)

    # Same DEX screen assertions, keyboard taps and checks as on x86-64.
    initial = capture("zero")
    if words:
        android["check_words"](capture, click, 240, 522, initial, fraction, None)
    else:
        android["check_integer"](capture, click, 240, 522, initial, fraction)
    require(guest.read(original) == guest.read(installed) == expected, "APK bytes changed")


def ready_card(frame, *, result):
    # The window transition may briefly expose the launcher behind the title.
    # Check the finished surface and distinguish the wide Run action from the
    # three narrower result actions before sending a confirmation.
    if frame.count(bytes.fromhex("171b24")) < 175_000:
        return False
    if frame.count(bytes.fromhex("242832")) < 20_000:
        return False
    def primary(x):
        at = 3*(480*932+x)
        r, g, b = frame[at:at+3]
        return b > 180 and b - max(r,g) > 80
    return primary(371) and primary(419) and primary(225) != result


def terminal(guest, suite):
    p = guest.phone
    arm["mobile"]["developer_page"](p, enable=True, prefix=suite + "-")
    tap(p, 175, 298)
    p.frame(suite + "-terminal", lambda f: f.count(bytes.fromhex("101319")) > 200_000)

    def command(line):
        def press(*codes, hold):
            if len(codes) == 1:
                codes = {"$": ("shift", "4"), "?": ("shift", "slash")}.get(codes[0], codes)
            p.qmp.call("send-key", keys=[dict(type="qcode", data=k) for k in codes],
                       **{"hold-time": hold})
        gui["type_console_text"](line, press)
        guest.key("ret")
        p.settle()

    if suite == "java":
        samples = (
            ("java sum.class total", "sum", b"total = 31\n"),
            ("java -jar orbit.jar 12", "fib", b"F(12) = 144\n"),
            ("java -jar order.jar 7", "cart", b"Items 7 = 1043\n"),
        )
        name = "order.jar"
    else:
        # x86 files remain inspectable on ARM. Never silently interpret
        # them or publish a redirected file on an incompatible processor.
        for ext, label in (("orbimg", "linux"), ("exe", "windows")):
            path = "/home/user/hello." + ext
            before = guest.read(path)
            require(before, "missing architecture guard input")
            command("compat run hello." + ext + " > " + label)
            command("echo $? > status" + label)
            guest.expect("/home/user/status" + label, lambda data: data.strip() == b"1")
            require(guest.read("/home/user/" + label) is None, "foreign code wrote output")
            require(guest.read(path) == before, "input changed during launch")
        p.frame("compat-rejected")
        command("compat inspect hello.orbimg > abi")
        guest.expect("/home/user/abi", lambda data: b"ORBIMG" in data and b"Linux ABI" in data)
        command("compat inspect hello.exe > review")
        guest.expect("/home/user/review", lambda data: b"PE32+" in data and b"KERNEL32" in data)
        command("cat review")
        p.frame("compat-inspection")
        return
    for line, file, expected in samples:
        command(line + " > " + file)
        p.frame(suite + "-" + file)
        guest.expect("/home/user/" + file, lambda data: data == expected)
    command("cat " + " ".join(file for _, file, _ in samples))
    output = p.frame(suite + "-transcripts")
    command("compat open " + name)
    review = p.frame(suite + "-review", lambda f: ready_card(f, result=False)
                     and fraction(f, output, CARD) > 0.07)
    p.settle()
    tap(p, 334, 944)
    p.frame(suite + "-run", lambda f: ready_card(f, result=True)
            and fraction(f, review, CARD) > 0.02)


def run(args, suite, root):
    subprocess.run([args.verifier, "seed-" + suite, root / "phone.img"], check=True, timeout=8)
    with arm["boot"](args, root, suite) as base:
        guest = Guest(args, root, base)
        guest.phone.settle()
        if suite in ("words", "calculator"):
            activity(guest, suite)
        else:
            terminal(guest, suite)
        text = base.log.read_text(errors="replace")
        if suite in ("words", "calculator"):
            check_native(text)
        require(text.count("Orbita Phone ARM64 EL1") == 1, "unexpected guest reset")
        for marker in ("ARM64 panic", "ARM64 fault", "disk error", "incomplete", "flushed=false"):
            require(marker not in text, "unexpected ARM64 guest error")
    print(f"ARM64_{suite.upper()}_PASS", flush=True)


if __name__ == "__main__":
    parser = arguments(__doc__)
    suites = ("words", "calculator", "java", "compat")
    parser.add_argument("--suite", choices=suites, help="run only this example")
    args = parse(parser)
    for selected in (args.suite,) if args.suite else suites:
        with tempfile.TemporaryDirectory(prefix="orbita-arm-apps-") as tmp:
            run(args, selected, Path(tmp))
