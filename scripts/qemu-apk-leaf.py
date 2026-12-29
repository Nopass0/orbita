#!/usr/bin/env python3
"""Read a single text document from a button's bound Fragment listener, offline."""
from functools import partial
from pathlib import Path
import tempfile

import apk_phone_trace as trace
from apk_phone_document import DATA, FILE, Document

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/leaf/Leaf.apk"
SOURCE = "/home/user/Загрузки/Leaf.apk"
SAVED = "/home/user/Android/dev.orbita.leaf.apk"
STATE = "/home/user/Android/.storage/dev.orbita.leaf.prs"
SHA256 = "4db645b13dd8e980e9bff17b618c7b07bd065262c7b4f811e091616c6f1d448e"
# The listener is constructed together with the view but cannot issue a
# request until its button is tapped. Each reply returns to the same page.
STEPS = (
    ("opened", ((2, 2), (26, 32))),
    ("cancelled-picker", ((11, 12),)),
    ("cancelled-confirm", ()),
    ("cancelled", ((4, 8),)),
    ("document-picker", ((11, 12),)),
    ("document-confirm", ()),
    ("document", ((31, 47),)),
)
visible = partial(trace.visible, rows={"main": (167, ())},
                  widths={"Choose a file": (102, 119), "Cancelled": (77, 92), DATA.decode(): (130, 149)})
flow = Document(SOURCE, SAVED, STATE, SHA256, STEPS, visible, "Choose a file", "LEAF_CHECK", 167)


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-leaf-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK, name="android_leaf",
                               seed="seed-android-leaf", runner=partial(flow.exercise, arm=args.arm),
                               source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
