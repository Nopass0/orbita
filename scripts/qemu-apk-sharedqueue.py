#!/usr/bin/env python3
"""Check one static Runnable across two callbacks on an Orbita Phone."""
from functools import partial
from pathlib import Path
import runpy
import tempfile

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/sharedqueue/SharedQueue.apk"
SHA256 = "2a283e110cda8fe35f910d80ff0a31256ba0b52a2f32fe0ff1f11da5694b89c1"
SOURCE = "/home/user/Загрузки/SharedQueue.apk"
SAVED = "/home/user/Android/dev.orbita.sharedqueue.apk"
# Same control, labels and ink bounds. Keep the original trace separate.
queue = runpy.run_path(str(HERE / "qemu-apk-mainqueue.py"))
visible, PROMPT, PASS = queue["visible"], queue["PROMPT"], queue["PASS"]

# Application and its Handler live in classes2.dex. The first click has
# four more services than the second, all in the class initializer.
OPEN = ((11, 11), (2, 2), (13, 14))
DELIVERIES = ((6, 6), (12, 17), (12, 16))
STEPS = (
    ("opened", 944, "queue", PROMPT, OPEN),
    ("delivered", 524, "queue", PASS, ((43, 55),) + DELIVERIES),
    ("again", 524, "queue", PASS, ((39, 51),) + DELIVERIES),
)


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, marker="SHARED_QUEUE_CHECK", visible=visible)


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-sharedqueue-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK,
                               name="android_sharedqueue", seed="seed-android-sharedqueue",
                               runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
