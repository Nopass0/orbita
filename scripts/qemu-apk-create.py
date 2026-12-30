"""Install the signed FactoryTypes sample and check two native Application events.

Use a test-android-bootstrap image. The Android card handles confirmation.
The developer terminal runs each verified Application without an Activity.
"""
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import time

import apk_phone_trace as trace
import arm_fixture
import check_android_native
import gui_fixture

android, tap, require = trace.android, trace.tap, trace.require
APK = Path(__file__).resolve().parents[1] / "crates/orbita-apk/tests/typenames/FactoryTypes.apk"
HASH = "556f83ed307cc199de0e75561d108ea62db82b5bc0acea3daf03b2e5e68b1610"
CERT = "591fd0109de3dbb899164b746a5d79b5e50a475c964c84f88347c6adcb9ebf02"
SIZE = 12615
SOURCE = "/home/user/probe.apk"
PACKAGE = "dev.orbita.typenames"
SAVED = f"/home/user/Android/{PACKAGE}.apk"
MARKER = "APK prologue "
REFUSED = "refused File unavailable in this home"
END = "Application.onCreate returned. No permissions or Activity."
FACTORY = "Ldev/orbita/application/JournalFactory;"
APP = "Ldev/orbita/typenames/NameApplication;"
# Five methods entered. The two other factory overrides stay unentered.
METHODS = (
    (6, 0x2C8, 4, 2, FACTORY, "<init>"),
    (8, 0x264, 11, 6, FACTORY, "instantiateApplication"),
    (11, 0x2E0, 4, 2, APP, "<init>"),
    (10, 0x2B4, 1, 1, FACTORY, "original"),
    (13, 0x2F8, 11, 5, APP, "onCreate"),
)


def verified_input():
    require(APK.is_file() and not APK.is_symlink() and APK.stat().st_size == SIZE,
            "unexpected FactoryTypes input")
    data = APK.read_bytes()
    require(hashlib.sha256(data).hexdigest() == HASH, "FactoryTypes digest mismatch")
    return data


def expected(arm):
    code = 844 if arm else 585
    return [
        f"verified v2 package={PACKAGE} primary-code-only",
        "loader files=2 classes=6 application=1/8",
        f"file sha256={HASH}",
        f"certificate sha256={CERT}",
        *(f"method={m} offset={at:#x} units={length} calls={calls} steps={calls} {owner}->{name}"
          for m, at, length, calls, owner, name in METHODS),
        f"factory returned={APP} entered=5 completed=5 calls=16 steps=16 stores=0 code={code}",
        f"BaseContext bound uid=1000 bytes={SIZE}",
        END,
    ]


def validate(text, arm, opens):
    """Pin service counts, ordering and the complete two-DEX lifecycle."""
    require(opens in (0, 1, 2), "invalid event count")
    boot = "Orbita Phone ARM64 EL1" if arm else "UEFI entry reached"
    other = "UEFI entry reached" if arm else "Orbita Phone ARM64 EL1"
    require(text.count(boot) == 1 and other not in text, "wrong boot")
    for bad in ("PANIC:", "Exception Type", "panicked at", "ARM64 panic", "ARM64 fault",
                "disk error", "flushed=false"):
        require(bad not in text, "abnormal guest")
    rows, events = [], []
    ready = not arm
    for line in text.splitlines():
        if line == arm_fixture.READY:
            require(arm and not ready, "wrong EL0 initialization")
            ready = True
            continue
        if MARKER in line:
            rows.append(line.split(MARKER, 1)[1].rstrip())
            continue
        if "ARM64 APK " in line or check_android_native.PREFIX in line:
            require(ready and rows and rows[0] == REFUSED, "event before refusal")
            require(rows[1:] == expected(arm) * len(events), "event before preceding return")
            records = trace.events(line, arm)
            require(len(records) == 1, "unexpected target or malformed event")
            events.extend(records)
    require(ready and rows and rows[0] == REFUSED, "missing negative control")
    require(rows[1:] == expected(arm) * opens, f"unexpected Application trace {rows}")
    code = 844 if arm else 585
    require(events == [(code, 16, 16)] * opens, f"unexpected native accounting {events}")
    # Every operation in these bodies requests a native service. The ARM
    # audit requires at least two complete events on a positive trace.
    if arm:
        if opens != 1:
            arm_fixture.check_native(text, review_only=not opens, require_compute=False)
    else:
        check_android_native.check(text, review_only=not opens, require_compute=False)
    return {"architecture": "aarch64" if arm else "x86_64", "apk_sha256": HASH,
            "events": len(events), "code_bytes": code, "services_per_open": 16,
            "methods_per_open": 5, "completed": END}


def exercise(phone, command, read, data, arm):
    def log():
        return phone.log.read_text(errors="replace")

    def untouched():
        require(read(SOURCE) == data and read(SAVED) == data, "source or installation changed")
        require(read(f"/home/user/Android/.storage/{PACKAGE}.prs") is None,
                "unexpected private writes")

    def wait(marker, count):
        deadline = time.monotonic() + 140
        while time.monotonic() < deadline:
            text = log()
            if text.count(MARKER + marker) >= count:
                return text
            require(text.count(MARKER + "refused ") <= 1, "guest refused the installed sample")
            time.sleep(0.3)
        raise TimeoutError("missing " + marker)

    home = phone.frame("before")
    require(read(SOURCE) == data and read(SAVED) is None, "unclean volume")
    before = android["review"](phone, False)
    require(read(SAVED) is None and MARKER not in log(), "premature installation")
    tap(phone, 340, 944, 2)
    phone.frame("installed", lambda f: trace.fraction(f, before, trace.SHEET, 35) > 0.022
                and trace.open_controls(f) is not None, timeout=70)
    deadline = time.monotonic() + 70
    while read(SAVED) != data:
        if time.monotonic() >= deadline:
            raise TimeoutError("installation missing from disk")
        time.sleep(0.3)
    untouched()
    require(MARKER not in log() and not trace.events(log(), arm), "application entered during install")
    mobile = android["mobile"]
    tap(phone, 78, 944, 2)
    phone.swipe(236, 1035, 237, 650)
    phone.frame("home-return", lambda f: trace.fraction(f, home, mobile["GRID"]) < 0.035)
    mobile["developer_page"](phone, enable=True, prefix="create-")
    tap(phone, 175, 298, 2)
    phone.frame("terminal", mobile["terminal_content"])
    command("apk-prologue --attach /home/user/missing.apk")
    validate(wait("refused ", 1), arm, 0)
    phone.settle()
    phone.frame("missing")
    for count, label in enumerate(("created", "reopened"), 1):
        command("apk-prologue --attach " + SAVED)
        validate(wait(END, count), arm, count)
        phone.settle(2)
        phone.frame(label)
        untouched()
    report = validate(log(), arm, 2)
    (phone.out / "create.json").write_text(json.dumps(report, indent=2) + "\n")
    print("APK_CREATE_PASS", report, flush=True)


def main():
    parser = trace.release["phone_arguments"](__doc__)
    parser.add_argument("--verify-only", action="store_true", help="verify the local sample without booting")
    args = trace.release["parse"](parser)
    data = verified_input()
    if args.verify_only:
        print("APK_CREATE_INPUT_PASS", HASH)
        return

    def seed(disk):
        subprocess.run([args.verifier.resolve(), "seed-android-prologue=" + str(APK), disk],
                       check=True, timeout=30)

    if args.arm:
        with tempfile.TemporaryDirectory(prefix="orbita-create-") as folder:
            root = Path(folder)
            seed(root / "phone.img")
            with arm_fixture.arm["boot"](args, root, "create") as base:
                guest = arm_fixture.Guest(args, root, base)
                guest.phone.settle()
                exercise(guest.phone, guest.line, guest.read, data, True)
        return

    def run(qmp, out, root, verifier):
        phone = android["Phone"](qmp, out, root)
        _, command, _, _ = gui_fixture.actions(qmp, out, root, verifier, "create")
        exercise(phone, command, android["Disk"](root, verifier).read, data, False)

    gui_fixture.run(args, run, seed=seed, network=False, portrait=True, cpus=2)


if __name__ == "__main__":
    main()
