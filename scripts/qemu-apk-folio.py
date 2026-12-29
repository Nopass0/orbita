#!/usr/bin/env python3
"""Open a document through a signed Fragment menu in an offline Orbita Phone."""
from functools import partial
from pathlib import Path
import tempfile

import apk_phone_trace as trace
from apk_phone_document import DATA, FILE, Document

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/folio/Folio.apk"
SOURCE = "/home/user/Загрузки/Folio.apk"
SAVED = "/home/user/Android/dev.orbita.folio.apk"
STATE = "/home/user/Android/.storage/dev.orbita.folio.prs"
SHA256 = "c4f26e1072ddbe7e82a44f4078e21350b1742d5ca78d3c1e0e6b8c253f8105b7"
# The Activity has no result callback. The real Fragment receives both
# replies. Its authorized read handles three blocks and EOF before returning.
STEPS = (
    ("opened", ((2, 2), (28, 36))),
    ("cancelled-menu", ()),
    ("cancelled-picker", ((11, 14),)),
    ("cancelled-confirm", ()),
    ("cancelled", ((4, 8),)),
    ("document-menu", ()),
    ("document-picker", ((11, 14),)),
    ("document-confirm", ()),
    ("document", ((31, 47),)),
    ("cleared", ((4, 4),)),
)
WIDTHS = {
    "open": ((68, 79), (134, 152)), "close": ((80, 95), (100, 119)),
    "Read text": ((65, 80),), "Choose a file": ((102, 119),),
    "Cancelled": ((77, 92),), DATA.decode(): ((130, 149),),
}


def visible(frame, screen, status, previous):
    if len(frame) != 480 * 1040 * 3:
        return None
    menu = screen == "menu"
    if menu and trace.glyphs(frame, 257) is not None:
        return None  # The signed XML has exactly one item.
    found = {}
    for label, y in (("close" if menu else "open", 144), (status, 203 if menu else 215)):
        value = trace.glyphs(frame, y)
        if value is None:
            return None
        span, mask = value
        if not any(low <= span <= high for low, high in WIDTHS[label]):
            return None
        if label in previous and len(previous[label] ^ mask) > len(previous[label]) // 5:
            return None
        found[label] = mask
    return found


flow = Document(SOURCE, SAVED, STATE, SHA256, STEPS, visible, "Choose a file", "FOLIO_CHECK", 203, menu=True)


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-folio-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK, name="android_folio",
                               seed="seed-android-folio", runner=partial(flow.exercise, arm=args.arm),
                               source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
