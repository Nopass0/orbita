#!/usr/bin/env python3
"""Exercise a D8 synchronized HashSet on x86-64 or ARM64 Orbita Phone."""
from functools import partial
from pathlib import Path
import tempfile

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/members/Members.apk"
SHA256 = "846445732a0420cab55cdce60dadab6bcbcac15d85b098fa61d5c77ab492bfd9"
SOURCE = "/home/user/Загрузки/Members.apk"
SAVED = "/home/user/Android/dev.orbita.members.apk"
# Both operations return boolean. D8 emits one extra goto for true.
STEPS = (
    ("opened", 944, "main", "Guest list", ((5, 5), (10, 12))),
    ("empty", 513, "main", "No entry", ((10, 11),)),
    ("added", 575, "main", "Welcome, Ada", ((10, 12),)),
    ("present", 513, "main", "Checked in", ((10, 12),)),
    ("duplicate", 575, "main", "Already here", ((10, 11),)),
    ("still-present", 513, "main", "Checked in", ((10, 12),)),
    ("duplicate-again", 575, "main", "Already here", ((10, 11),)),
)
ROWS = {"main": (459, ("Check guest", "Add guest"))}
WIDTHS = {"Guest list": (60, 80), "No entry": (56, 76), "Welcome, Ada": (95, 117),
          "Checked in": (73, 94), "Already here": (85, 106),
          "Check guest": (94, 116), "Add guest": (76, 97)}


def visible(frame, screen, status, previous):
    found = trace.visible(frame, screen, status, previous, rows=ROWS, widths=WIDTHS)
    if found is None:
        return None
    # The first two titles have similar widths. Check the actual masks
    # for change and also require identical labels on repeated outcomes.
    for label, mask in previous.items():
        if label != status and len(mask ^ found[status]) <= len(mask) // 5:
            return None
    return found


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, visible=visible, marker="SET_MONITOR_CHECK")


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-members-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK,
                               name="android_members", seed="seed-android-members",
                               runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
