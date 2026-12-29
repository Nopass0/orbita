#!/usr/bin/env python3
"""Check AppComponentFactory on the isolated offline phone, including local navigation."""
from functools import partial
import json
from pathlib import Path
import runpy
import tempfile
import time
from types import SimpleNamespace

import arm_fixture
import check_android_native

HERE = Path(__file__).resolve().parent
release = runpy.run_path(str(HERE / "qemu-apk-release.py"))
devices = runpy.run_path(str(HERE / "qemu-apk-devices.py"))
android, require, tap = release["android"], release["require"], release["tap"]
pin, fraction = devices["pin"], android["fraction"]
APK = HERE.parent / "crates/orbita-apk/tests/application/Application.apk"
SOURCE = "/home/user/Загрузки/Application.apk"
SAVED = "/home/user/Android/dev.orbita.application.apk"
STATE = devices["JOURNAL"]
# Factory, Application and the private provider share one cold start. Each
# Activity then uses its own factory call, onCreate and onClick events.
EVENTS = ((58, 62), (9, 9), (37, 39), (5, 5), (9, 9), (37, 39), (2, 2))


def events(text, arm):
    if arm:
        arm_fixture.check_native(text)
        rows = [tuple(map(int, match.groups())) for line in text.splitlines()
                if (match := arm_fixture.EVENT.fullmatch(line))]
    else:
        check_android_native.check(text)
        rows = [tuple(map(int, m.groups()[1:4])) for m in check_android_native.ENTRY.finditer(text)]
    require(tuple(row[1:] for row in rows) == EVENTS, f"wrong factory events {rows}")
    require(len({row[0] for row in rows}) == 1, "native code size changed")
    return rows


def exercise(phone, read, wait, expected, *, arm):
    require(read(SOURCE) == expected and read(STATE) is None, "wrong offline fixture")
    before = android["review"](phone, False)
    require(read(SAVED) is None and read(STATE) is None, "changed disk before approval")
    tap(phone, 340, 944, 2)
    wait()
    sheet = android["SHEET"]
    installed = phone.frame("installed", lambda f: fraction(f, before, sheet, 35) > 0.022)
    require(read(SAVED) == expected and read(STATE) is None, "unexpected installation state")
    check = arm_fixture.check_native if arm else check_android_native.check
    check(phone.log.read_text(errors="replace"), review_only=True)
    tap(phone, 340, 944, 3)
    opened = phone.frame("initial", lambda f: len(pin["buttons"](f)) == 1
                         and fraction(f, installed, sheet) > 0.07
                         and not pin["primary"](f, pin["content"]["action"]))

    def expect(path, data):
        deadline = time.monotonic() + 45
        while time.monotonic() < deadline:
            value = read(path)
            if value is not None:
                require(value == data, "wrong Application launch count or APK binding")
                return
            time.sleep(0.25)
        raise TimeoutError("Application.onCreate did not persist its journal")

    # Reuse the two-window assertions from the cold-restart fixture without
    # starting a server or emulating its network, disk or input channels.
    devices["journal"](phone, SimpleNamespace(body=expected), opened, read, expect, 1)
    require(read(SOURCE) == read(SAVED) == expected, "APK changed")
    rows = events(phone.log.read_text(errors="replace"), arm)
    result = {"target": "arm64" if arm else "x86_64", "launches": 1,
              "code_bytes": rows[0][0], "events": [row[1:] for row in rows]}
    (phone.out / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print("FACTORY_CHECK", result, flush=True)


def main():
    args = release["parse"](release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-factory-") as temp:
        release["check"](args, Path(temp).resolve(), APK,
                         name="android_factory", seed="seed-android-factory",
                         runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
