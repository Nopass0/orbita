#!/usr/bin/env python3
"""Install and search for an original Windows application in offline Orbita.

The upstream W64DevKit launcher handles a missing shell by displaying its
own MessageBoxW. This test covers the launcher, not the entire toolchain.
"""
from pathlib import Path
import runpy
from tempfile import TemporaryDirectory

from gui_fixture import arguments, changed, run, touch

APP = runpy.run_path(str(Path(__file__).with_name("qemu-compat-portable.py")))
WINDOW = APP["WINDOW"]
require = APP["require"]
NAME = "w64devkit.exe"
COPY = "Portable/" + NAME


def check_symbol(frame, x=633, top=180, bottom=530):
    """Check the black terminal and pale ~$ of this exact upstream PNG.

    The default desktop grid puts the first result in the same column.
    Its row moves as the number of built-in entries changes. A generic
    display glyph, an empty result or a solid black tile cannot pass.
    """
    width, height, rgb = frame
    require(len(rgb) == 3 * width * height, "incomplete RGB frame")
    require(30 <= x <= width - 30 and 0 <= top < bottom <= height, "bad icon bounds")
    rows = []
    for y in range(top, bottom):
        offset = (y * width + x - 27) * 3
        line = rgb[offset:offset + 54 * 3]
        if sum(max(line[i:i + 3]) <= 14 for i in range(0, len(line), 3)) >= 18:
            rows.append(y)
    require(20 <= len(rows) <= 56 and rows[-1] - rows[0] <= 56,
            f"expected one black terminal tile, found {len(rows)} rows")
    whites = 0
    for y in range(rows[0], (rows[0] + rows[-1]) // 2 + 1):
        for col in range(x - 24, x + 1):
            pos = (y * width + col) * 3
            color = rgb[pos:pos + 3]
            whites += min(color) >= 147 and max(color) - min(color) <= 38
    require(5 <= whites <= 105, f"unexpected terminal glyph, found {whites} light pixels")
    return rows[0], rows[-1], whites


def exercise(qmp, out, root, verifier, data):
    ui = APP["Desktop"](qmp, out, root, verifier, "shortcut")
    ui.persisted(NAME, data)
    confirmation = ui.manage(NAME, "install")
    APP["absent"](root, verifier, COPY)
    ui.no_worker()
    touch(qmp, 1050, WINDOW["button_row"](confirmation, (1005, 596, 1113, 720)))
    catalog = ui.capture("catalog")
    require(changed(confirmation, catalog, APP["BODY"]) > 0.035, "missing personal catalog")
    ui.persisted(COPY, data)
    ui.close()
    ui.key("ctrl", "spc")
    ui.wait()
    ui.type_text("windows w64devkit")
    ui.wait()
    search = ui.capture("search")
    ui.no_worker()
    print("W64DevKit terminal symbol", check_symbol(search), flush=True)
    ui.key("ret")
    review = ui.capture("review")
    ui.no_worker()
    require(changed(search, review, APP["BODY"]) > 0.05, "search did not open a review")
    WINDOW["finish_launcher"](qmp, ui.serial, ui.capture, review)
    ui.persisted(COPY, data)
    ui.persisted(NAME, data)
    print("W64DEVKIT_SHORTCUT_PASS", flush=True)


def main():
    parser = arguments(__doc__)
    parser.add_argument("--launcher", type=Path, required=True,
                        help="W64DevKit 2.12.1 x64 launcher, requires tesseract-ocr-eng")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="orbita-shortcut-") as temp:
        work = Path(temp)
        WINDOW["prepare_launcher"](args.launcher, work)
        data = (work / NAME).read_bytes()
        run(args, lambda *a: exercise(*a, data), cpus=2, seed="seed-launcher=" + str(work.resolve()))


if __name__ == "__main__":
    main()
