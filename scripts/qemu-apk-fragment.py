#!/usr/bin/env python3
"""Exercise an SDK Fragment on one offline Orbita Phone, including a fresh second Open."""
from functools import partial
from pathlib import Path
import tempfile

import apk_phone_trace as trace

ROOT = Path(__file__).resolve().parents[1]
DIGESTS = {
    "fragment": "9dac21e055420e7940ed554768d6556a1c7f3ae89182e970b6c7ad5ddb419c28",
    "args": "6deb824eedd5a1524100397797555c8b71b224b5324b3b218a6accac667f5e9f",
}
# The Activity constructor has its own event. The Activity's onCreate,
# ReaderFragment constructor, attach, create, view, viewCreated and resume
# share one native reservation and instruction budget.
OPEN = {"fragment": ((2, 2), (31, 37)), "args": ((2, 2), (43, 49))}
TITLES = {"fragment": "Fragment ready", "args": "Arguments ready"}
# Neither the XML's initial caption (~43px) nor the Bundle's overwritten
# value (~37px) may satisfy the callback or the second launch.
visible = partial(trace.visible, rows={"page": (167, ())},
                  widths={"Fragment ready": (129, 144), "Arguments ready": (140, 156),
                          "Pressed": (63, 73)})


def steps(app):
    return (
        ("opened", 944, "page", TITLES[app], OPEN[app]),
        ("pressed", 167, "page", "Pressed", ((4, 4),)),
        ("reopened", 944, "page", TITLES[app], OPEN[app]),
        ("pressed-again", 167, "page", "Pressed", ((4, 4),)),
    )


def snapshot(app, read, stage):
    trace.require(read(f"/home/user/Android/.storage/dev.orbita.{app}.prs") is None,
                  f"unexpected private record at {stage}")


def exercise(phone, read, wait, expected, *, arm, app, source, saved):
    trace.exercise(phone, read, wait, expected, arm=arm, source=source, saved=saved,
                   digest=DIGESTS[app], steps=steps(app), visible=visible,
                   snapshot=partial(snapshot, app, read), marker=app.upper() + "_CHECK")


def inputs(app):
    if app not in DIGESTS:
        raise ValueError("unknown Fragment sample")
    apk = ROOT / f"crates/orbita-apk/tests/{app}/{app.capitalize()}.apk"
    source = f"/home/user/Загрузки/{apk.name}"
    saved = f"/home/user/Android/dev.orbita.{app}.apk"
    return apk, source, saved


def main():
    parser = trace.release["phone_arguments"](__doc__)
    parser.add_argument("--app", choices=tuple(DIGESTS), default="fragment")
    args = trace.release["parse"](parser)
    app = args.app
    apk, source, saved = inputs(app)
    runner = partial(exercise, arm=args.arm, app=app, source=source, saved=saved)
    with tempfile.TemporaryDirectory(prefix=f"orbita-{app}-") as temp:
        trace.release["check"](args, Path(temp).resolve(), apk, name="android_" + app,
                               seed="seed-android-" + app, runner=runner, source=source, saved=saved)


if __name__ == "__main__":
    main()
