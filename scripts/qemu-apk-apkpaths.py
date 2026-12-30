#!/usr/bin/env python3
"""Read the verified APK and persist its ZIP header in the private Orbita profile."""
from functools import partial
import hashlib
from pathlib import Path
import tempfile
import time

import apk_phone_trace as trace

ROOT = Path(__file__).resolve().parents[1]
APK = ROOT / "crates/orbita-apk/tests/apkpaths/ApkPaths.apk"
SOURCE = "/home/user/Загрузки/ApkPaths.apk"
READ_APK = APK.parent / "read/AppRead.apk"
READ_SOURCE = "/home/user/Загрузки/AppRead.apk"
READ_SHA256 = "329904dd340ccd11ea9b09f93d0dc87e346a92c9de441febc20ecc9706285ea2"
LIST_APK = APK.parent / "list/AppList.apk"
LIST_SOURCE = "/home/user/Загрузки/AppList.apk"
LIST_SHA256 = "3a5a87df249f6c2baaaecf30c731dba40489ab1e08eaf23f79bccf9df8447e5a"
PACKAGE = "dev.orbita.apkpaths"
SAVED = f"/home/user/Android/{PACKAGE}.apk"
STATE = f"/home/user/Android/.storage/{PACKAGE}.prs"
SHA256 = "8eaf563e57546a0b2d56d070134c3207d2cfd66c863d7b5c30612b8a63517f79"

# One event covers the verified Application constructor, attach and create.
# Each fresh Open then runs the two Activity callbacks.
START = ((51, 53), (2, 2))
STEPS = (
    ("opened", 944, "home", "Ready", START + ((54, 70),)),
    ("saved", 513, "home", "Header verified", ((76, 118),)),
    ("reopened", 944, "home", "Header verified", START + ((69, 108),)),
    ("cleared", 575, "home", "Ready", ((50, 65),)),
    ("rechecked", 944, "home", "Ready", START + ((54, 70),)),
)
# The same Activity follows both startup variants. The first and last
# launches reach the terminal IOException handler. Only the middle one
# can read header.bin and save the observed length and second byte.
READ_START = {"opened": (68, 71), "reopened": (83, 87), "rechecked": (68, 71)}
READ_STEPS = tuple(
    (stage, point, screen, label, (READ_START[stage], *events[1:]) if stage in READ_START else events)
    for stage, point, screen, label, events in STEPS
)
# Count entries using the same three services before and after each user action.
# Only the next Application launch observes what the Activity just changed.
LIST_STEPS = tuple(
    (stage, point, screen, label, ((105, 107), *events[1:]) if stage in READ_START else events)
    for stage, point, screen, label, events in STEPS
)
ROWS = {"home": (459, ("Save header", "Clear"))}
WIDTHS = {"Ready": (57, 70), "Header verified": (143, 163),
          "Save header": (98, 116), "Clear": (37, 51)}
visible = partial(trace.visible, rows=ROWS, widths=WIDTHS)


def record(saved, *, startup_read=False, observed=False, entries=None):
    # Encode the complete private state independently from the kernel.
    # Unexpected fields, paths, files or other APK versions must fail.
    owner = PACKAGE.encode("ascii")
    root = b"/data/user/0/" + owner + b"/files"
    code = b"/data/app/" + owner + b"/base.apk"
    raw = bytearray(b"ORBPREF\x02" if saved else b"ORBPREF\x01")
    values = {b"apk": code, b"directory": root, b"readable": True, b"root": root}
    if startup_read:
        values[b"magic"] = ord("P")
        if observed:
            values.update({b"count": 4, b"signature": ord("K")})
    digest = READ_SHA256 if startup_read else SHA256
    if entries is not None:
        trace.require(not startup_read and type(entries) is int and entries in (0, 1), "invalid file list")
        digest = LIST_SHA256
        values.update({b"before": entries, b"entries": entries, b"names": entries, b"backups": False,
                       b"directory0": True, b"first": b"cache", b"root0": b"cache", b"roots": 2})
    raw += bytes([len(owner)]) + owner + bytes.fromhex(digest) + bytes([len(values)])
    for key, value in sorted(values.items()):
        raw += b"\x07startup" + bytes([len(key)]) + key
        if isinstance(value, bool):
            raw += bytes([1, value])
        elif isinstance(value, int):
            raw += b"\x00" + value.to_bytes(4, "little", signed=True)
        else:
            raw += b"\x02" + len(value).to_bytes(2, "little") + value
    if saved:
        raw += b"\x01\x0aheader.bin\x01\x04\x00PK\x03\x04"
    return bytes(raw)


def snapshot(read, stage, *, startup_read=False, startup_list=False):
    if stage in ("review", "installed"):
        trace.require(read(STATE) is None, "startup ran before Open")
        return None
    stages = [step[0] for step in STEPS]
    index = stages.index(stage)

    def entry_count(name):
        return int(name in ("reopened", "cleared")) if startup_list else None

    def state(name):
        # Clearing the file does not erase the preferences written on the
        # preceding successful read. A missing file never fabricates zeroes.
        return record(name in ("saved", "reopened"), startup_read=startup_read, entries=entry_count(name),
                      observed=name in ("reopened", "cleared", "rechecked"))

    expected = state(stage)
    previous = state(stages[index - 1]) if index else None
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        data = read(STATE)
        if data == expected:
            report = {"bytes": len(data), "sha256": hashlib.sha256(data).hexdigest(),
                      "header.bin": "504b0304" if stage in ("saved", "reopened") else None}
            if startup_read:
                report["magic"] = ord("P")
                if stage in ("reopened", "cleared", "rechecked"):
                    report.update(count=4, signature=ord("K"))
            if startup_list:
                report["entries_at_open"] = entry_count(stage)
            return report
        trace.require(data == previous, f"unexpected startup paths or private files at {stage}")
        time.sleep(0.3)
    raise TimeoutError(f"missing private update at {stage}")


def exercise(phone, read, wait, expected, *, arm, startup_read=False, startup_list=False):
    if startup_list:
        source, digest, steps, marker = LIST_SOURCE, LIST_SHA256, LIST_STEPS, "APKLIST_CHECK"
    elif startup_read:
        source, digest, steps, marker = READ_SOURCE, READ_SHA256, READ_STEPS, "APKREAD_CHECK"
    else:
        source, digest, steps, marker = SOURCE, SHA256, STEPS, "APKPATHS_CHECK"
    trace.exercise(phone, read, wait, expected, arm=arm, saved=SAVED, source=source,
                   digest=digest, steps=steps, visible=visible, marker=marker,
                   snapshot=partial(snapshot, read, startup_read=startup_read, startup_list=startup_list))


def main():
    parser = trace.release["phone_arguments"](__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--startup-list", action="store_true",
                      help="verify fileList, list and listFiles counts on every fresh Open")
    mode.add_argument("--startup-read", action="store_true",
                        help="check signed APK and private FileInputStream reads after super")
    args = trace.release["parse"](parser)
    apk, source, name = ((READ_APK, READ_SOURCE, "apkread") if args.startup_read
                         else (APK, SOURCE, "apkpaths"))
    if args.startup_list:
        apk, source, name = LIST_APK, LIST_SOURCE, "apklist"
    with tempfile.TemporaryDirectory(prefix=f"orbita-{name}-") as temp:
        trace.release["check"](args, Path(temp).resolve(), apk, name=f"android_{name}",
                               seed=f"seed-android-{name}",
                               runner=partial(exercise, arm=args.arm, startup_read=args.startup_read,
                                              startup_list=args.startup_list),
                               source=source, saved=SAVED)


if __name__ == "__main__":
    main()
