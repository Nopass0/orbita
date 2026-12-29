#!/usr/bin/env python3
"""Check a signed Fragment's real options menu and restore it on a second Open, offline."""
from functools import partial
from pathlib import Path
import tempfile

import apk_phone_trace as trace

ROOT = Path(__file__).resolve().parents[1]
APK = ROOT / "crates/orbita-apk/tests/toolbar/Toolbar.apk"
SOURCE = "/home/user/Загрузки/Toolbar.apk"
SAVED = "/home/user/Android/dev.orbita.toolbar.apk"
SHA256 = "6310760ca1e6a895fed706f1003fa3bd489b80267aba9ee8bec3d3211ffe60a2"
# Constructor, then one protected Activity event covering the real Fragment
# constructor, onCreate, onCreateView and onCreateOptionsMenu.
OPEN = ((2, 2), (33, 43))
MENU = 144
BACK = (36, 90)
PAGE = 215
FIRST = 203
SECOND = 257
STEPS = (
    ("opened", 944, "page", "Select action", OPEN),
    ("initial-menu", MENU, "short", "Apply", ()),
    ("back-to-page", BACK, "page", "Select action", ()),
    ("open-again", MENU, "short", "Apply", ()),
    ("apply", FIRST, "page", "Applied", ((8, 11),)),
    ("revealed", MENU, "full", "Apply", ()),
    ("pick-extra", SECOND, "page", "Extra selected", ((8, 14),)),
    ("hidden", MENU, "short", "Apply", ()),
    ("reset", SECOND, "page", "Reset", ((6, 14),)),
    ("ordinary-tap", PAGE, "page", "Tapped page", ((4, 4),)),
    ("before-exit", MENU, "short", "Apply", ()),
    ("apply-again", FIRST, "page", "Applied", ((8, 11),)),
    ("reopened", 944, "page", "Select action", OPEN),
    ("fresh-menu", MENU, "short", "Apply", ()),
    ("restored", BACK, "page", "Select action", ()),
)
WIDTHS = {
    "Apply": (37, 47), "Extra action": (83, 95), "Reset title": (69, 80),
    "Select action": (104, 119), "Tapped page": (103, 118),
    "Applied": (58, 70), "Extra selected": (115, 132), "Reset": (42, 54),
}
# Orbita owns the menu toggle in either shell language. The rows below
# always use the app's signed XML, including the order after setVisible.
HEADERS = {
    "open": ((68, 79), (134, 152)),
    "close": ((80, 95), (100, 119)),
}


def visible(frame, screen, status, previous):
    if len(frame) != 480 * 1040 * 3:
        return None
    header = "open" if screen == "page" else "close"
    rows = [(header, MENU)]
    if screen == "page":
        rows.append((status, PAGE))
    else:
        labels = ["Apply", "Reset title"]
        if screen == "full":
            labels.insert(1, "Extra action")
        elif screen != "short" or trace.glyphs(frame, SECOND + 54) is not None:
            return None
        rows.extend((label, FIRST + 54 * i) for i, label in enumerate(labels))
    found = {}
    for label, y in rows:
        value = trace.glyphs(frame, y)
        if value is None:
            return None
        width, mask = value
        bounds = HEADERS[label] if label in HEADERS else (WIDTHS[label],)
        if not any(lo <= width <= hi for lo, hi in bounds):
            return None
        if label in previous and len(mask ^ previous[label]) > len(previous[label]) // 5:
            return None
        if label == "Tapped page" and "Select action" in previous:
            if len(mask ^ previous["Select action"]) <= len(mask) // 3:
                return None
        found[label] = mask
    return found


def snapshot(read, stage):
    trace.require(read("/home/user/Android/.storage/dev.orbita.toolbar.prs") is None,
                  f"unexpected private storage at {stage}")


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, visible=visible, marker="TOOLBAR_CHECK",
                   snapshot=partial(snapshot, read))


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-toolbar-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK, name="android_toolbar",
                               seed="seed-android-toolbar", runner=partial(exercise, arm=args.arm),
                               source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
