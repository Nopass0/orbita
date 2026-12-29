#!/usr/bin/env python3
"""Open one text document from a signed APK in an offline Orbita phone."""
from functools import partial
import json
from pathlib import Path
import runpy
import tempfile

import arm_fixture
import check_android_native

HERE = Path(__file__).resolve().parent
release = runpy.run_path(str(HERE / "qemu-apk-release.py"))
content = runpy.run_path(str(HERE / "qemu-apk-content.py"))
android, require, tap = release["android"], release["require"], release["tap"]
fraction, sheet, choices = android["fraction"], android["SHEET"], content["choices"]
APK = HERE.parent / "crates/orbita-apk/tests/attach/Attachment.apk"
SOURCE = "/home/user/Загрузки/Attachment.apk"
SAVED = "/home/user/Android/dev.orbita.attach.apk"
STATE = "/home/user/Android/.storage/dev.orbita.attach.prs"
FILE = "/home/user/Документы/Note.txt"
DATA = b"Orbita\nLocal document\n"
# Services / metered steps for constructor and onCreate, then two pairs
# of onClick and onActivityResult. The final callback queries the cursor.
EVENTS = ((2, 2), (24, 31), (19, 23), (8, 11), (19, 23), (81, 109))


def events(text, arm):
    if arm:
        arm_fixture.check_native(text)
        rows = [tuple(map(int, match.groups())) for line in text.splitlines()
                if (match := arm_fixture.EVENT.fullmatch(line))]
    else:
        check_android_native.check(text)
        rows = [tuple(map(int, m.groups()[1:4])) for m in check_android_native.ENTRY.finditer(text)]
    require(tuple(row[1:] for row in rows) == EVENTS, f"wrong document events {rows}")
    require(len({row[0] for row in rows}) == 1, "native code size changed")
    return rows


def changed(before, after):
    buttons = choices(after)
    if len(buttons) != 3:
        return False
    top, _, bottom = buttons
    # Two result lines above the controls, one filename below them.
    return all(fraction(after, before, (65, start, 415, end), 30) > 0.004
               for start, end in [(top - 140, top - 78), (top - 77, top - 27),
                                  (bottom + 29, bottom + 91)])


def exercise(phone, read, wait, expected, *, arm):
    require(read(SOURCE) == expected and read(FILE) == DATA, "wrong offline inputs")
    before = android["review"](phone, False)
    require(read(SAVED) is None and read(STATE) is None, "changed disk before approval")
    tap(phone, 340, 944, 2)
    wait()
    installed = phone.frame("installed", lambda f: fraction(f, before, sheet, 35) > 0.022)
    require(read(SAVED) == expected, "installed APK differs")
    check = arm_fixture.check_native if arm else check_android_native.check
    check(phone.log.read_text(errors="replace"), review_only=True)
    tap(phone, 340, 944, 3)
    opened = phone.frame("attachment", lambda f: len(choices(f)) == 3
                         and fraction(f, installed, sheet) > 0.07
                         and not content["primary"](f, content["action"]))
    cancelled = content["choose"](phone, opened, "cancelled", 2, False)
    require(read(STATE) is None and read(FILE) == DATA, "cancel modified data")
    content["choose"](phone, cancelled, "selected", 2, True)
    phone.frame("document", lambda f: changed(cancelled, f))
    require(read(SAVED) == read(SOURCE) == expected, "APK changed")
    require(read(STATE) is None and read(FILE) == DATA, "unexpected write")
    rows = events(phone.log.read_text(errors="replace"), arm)
    result = {"target": "arm64" if arm else "x86_64", "input_bytes": len(DATA),
              "code_bytes": rows[0][0], "events": [row[1:] for row in rows]}
    (phone.out / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print("DOCUMENT_CHECK", result, flush=True)


def main():
    args = release["parse"](release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-document-") as temp:
        release["check"](args, Path(temp).resolve(), APK,
                         name="android_document", seed="seed-android-document",
                         runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
