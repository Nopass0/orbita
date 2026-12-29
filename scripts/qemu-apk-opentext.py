#!/usr/bin/env python3
"""Cancel then grant one OPEN_DOCUMENT read from a signed APK in an offline Orbita Phone."""
from functools import partial
from pathlib import Path
import tempfile

import apk_phone_trace as trace
from apk_phone_document import DATA, FILE, Document

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/opentext/OpenText.apk"
SOURCE = "/home/user/Загрузки/OpenText.apk"
SAVED = "/home/user/Android/dev.orbita.opentext.apk"
STATE = "/home/user/Android/.storage/dev.orbita.opentext.prs"
SHA256 = "bc04cb9838bab1d7d34275529a45774d63f60ab635ebd839733605d690029365"
# Constructor and onCreate, then two pairs of open and onActivityResult.
# Reading 8 + 8 + 7 bytes splits two UTF-8 sequences between buffers.
EVENTS = ((2, 2), (10, 12), (9, 10), (4, 8), (9, 10), (29, 45))
# The offline CI collector reads the frame names and verified native
# events for each transition. Confirmation itself remains a shell action.
STEPS = (
    ("opened", EVENTS[:2]),
    ("cancelled-picker", EVENTS[2:3]),
    ("cancelled-confirm", ()),
    ("cancelled", EVENTS[3:4]),
    ("document-picker", EVENTS[4:5]),
    ("document-confirm", ()),
    ("document", EVENTS[5:]),
)
ROWS = {"main": (490, ("Choose text",))}
WIDTHS = {"Select a document": (176, 199), "Cancelled": (88, 109),
          DATA.decode(): (153, 173), "Choose text": (94, 115)}
visible = partial(trace.visible, rows=ROWS, widths=WIDTHS)


flow = Document(SOURCE, SAVED, STATE, SHA256, STEPS, visible, "Select a document", "OPENTEXT_CHECK", 544)
unchanged, exercise = flow.unchanged, flow.exercise


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-opentext-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK, name="android_opentext",
                               seed="seed-android-opentext", runner=partial(exercise, arm=args.arm),
                               source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
