#!/usr/bin/env python3
"""Query a selected document's name and read its contents in one offline grant."""
from functools import partial
from pathlib import Path
import tempfile

import apk_phone_trace as trace
from apk_phone_document import DATA, FILE, Document

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/byline/Byline.apk"
SOURCE = "/home/user/Загрузки/Byline.apk"
SAVED = "/home/user/Android/dev.orbita.byline.apk"
STATE = "/home/user/Android/.storage/dev.orbita.byline.prs"
SHA256 = "f39a7641ff1508a1ceb130b55e8ed8d02fe6c119289a7f4991012bf0b67ce775"
# The listener is constructed together with the view but cannot issue a
# request until its button is tapped. Each reply returns to the same page.
STEPS = (
    ("opened", ((2, 2), (30, 37))),
    ("cancelled-picker", ((11, 12),)),
    ("cancelled-confirm", ()),
    ("cancelled", ((7, 11),)),
    ("document-picker", ((11, 12),)),
    ("document-confirm", ()),
    ("document", ((46, 73),)),
)


def visible(frame, screen, status, previous):
    # The name must come from the cursor, the body from the document stream.
    # Neither label may survive a cancellation.
    name = "Note.txt"
    granted = status == DATA.decode()
    rows = {"main": (167, (status,) if granted else ())}
    widths = {"Choose a file": (102, 119), "Cancelled": (77, 92),
              name: (60, 76), DATA.decode(): (114, 131)}
    if not granted and trace.glyphs(frame, 221) is not None:
        return None
    return trace.visible(frame, screen, name if granted else status, previous, rows=rows, widths=widths)


flow = Document(SOURCE, SAVED, STATE, SHA256, STEPS, visible, "Choose a file", "BYLINE_CHECK", 167)


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-byline-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK, name="android_byline",
                               seed="seed-android-byline", runner=partial(flow.exercise, arm=args.arm),
                               source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
