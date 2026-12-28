#!/usr/bin/env python3
"""Exercise all Orbita Office editors on a disposable disk with real input."""
import io
import re
import time
from zipfile import ZipFile
from xml.etree import ElementTree as XML

from gui_fixture import actions, arguments, gui, run, touch


def office_view(frame):
    """Map the dark-theme toolbar to its source bitmap even after resizing."""
    width, _, pixels = frame
    for m in re.finditer(rb"(?:\x21\x2a\x3b){650,}", pixels):
        if m.start() % 3:
            continue
        x, y = m.start() // 3 % width, m.start() // (3 * width)
        scale = len(m[0]) / (3 * 1024)
        if 0.6 <= scale <= 1.15:
            return lambda a, b: (x + round(a * scale), y + round(b * scale))
    raise RuntimeError("no Office toolbar in the window")


def part(data, path):
    with ZipFile(io.BytesIO(data)) as package:
        if package.testzip():
            raise ValueError("OOXML package checksum mismatch")
        return XML.fromstring(package.read(path))


def slide_fields(tree):
    fields = {}
    for shape in tree.findall("{*}cSld/{*}spTree/{*}sp"):
        ph = shape.find("{*}nvSpPr/{*}nvPr/{*}ph")
        if ph is None:
            continue
        key = (ph.get("type"), ph.get("idx", "0"))
        if key in fields:
            raise ValueError(f"duplicate placeholder {key}")
        fields[key] = "\n".join("".join(t.text or "" for t in p.findall(".//{*}t"))
                                for p in shape.findall("{*}txBody/{*}p"))
    return fields


def exercise(qmp, out, root, verifier):
    serial = root / "serial.log"
    key, _, capture, persisted = actions(qmp, out, root, verifier, "office")

    def type_text(text):
        special = {
            " ": ("spc",), ".": ("dot",), "\n": ("ret",), "\t": ("tab",),
            "=": ("equal",), "(": ("shift", "9"), ")": ("shift", "0"),
            '"': ("shift", "apostrophe"), ",": ("comma",), ":": ("shift", "semicolon"),
            "<": ("shift", "comma"), ">": ("shift", "dot"), "/": ("slash",),
        }
        for c in text:
            if c.isupper():
                key("shift", c.lower())
            else:
                key(*special.get(c, (c,)))

    def mounted(name):
        # The launcher reserves a closable window before the application
        # publishes its first frame. Wait for the toolbar on the actual GOP.
        until = time.monotonic() + 90
        while True:
            image = capture(name)
            try:
                return office_view(image)
            except RuntimeError:
                if time.monotonic() >= until:
                    raise

    def saved(name, *, export=False, expected=None):
        key(*(("ctrl", "shift", "s") if export else ("ctrl", "s")))
        gui["wait_for_gui_cycles"](serial, 3)
        data = persisted(name, expected)
        if not data:
            raise ValueError("no saved data for " + name)
        (out / name).write_bytes(data)
        return data

    gui["wait_ready"](serial, "software", 140)
    gui["wait_for_gui_cycles"](serial, 1)
    key("meta_l")
    gui["wait_for_gui_cycles"](serial, 1)
    type_text("office")
    capture("launcher")
    key("ret")
    xy = mounted("blank")

    def click(x, y):
        touch(qmp, *xy(x, y))
        time.sleep(0.45)

    def tool(n):
        click(78 + 124*n, 92)

    tool(0)
    type_text("North Harbor\n")
    key("ctrl", "b")
    type_text("Daily report")
    key("ctrl", "b")
    type_text("\nMorning and evening departures")
    key("ctrl", "z")
    key("ctrl", "y")
    doc = saved("Document-001.docx")
    capture("document")
    tree = part(doc, "word/document.xml")
    content = ["".join(t.text or "" for t in p.findall(".//{*}t"))
               for p in tree.findall(".//{*}p")]
    if content != ["North Harbor", "Daily report", "Morning and evening departures"]:
        raise ValueError(f"unexpected text after undo and redo {content!r}")
    if tree.find(".//{*}b") is None or b"Title" not in XML.tostring(tree):
        raise ValueError("missing title style or bold run")
    saved("Document-001.txt", export=True, expected="\n".join(content).encode())

    click(333, 32)
    type_text("Morning\t18\n24\n")
    tool(3)
    capture("formula")
    key("ret")
    click(156, 262)
    type_text("Evening\nTotal")
    key("ret")
    click(409, 229)
    type_text('=IF(B1<B2,"OK",1/0)\n=COUNTIF(B1:B2,">=20")\n=B1<B2\n')
    click(409, 263)
    book = saved("Workbook-001.xlsx")
    capture("workbook")
    sheet = part(book, "xl/worksheets/sheet1.xml")
    cell = sheet.find(".//{*}c[@r='B3']")
    if (cell is None or cell.findtext("{*}f") != "SUM(B1:B2)"
            or cell.findtext("{*}v") != "42"):
        raise ValueError("formula or cached result missing from the workbook")
    for at, formula, value, kind in [
            ("C1", 'IF(B1<B2,"OK",1/0)', "OK", "str"),
            ("C2", 'COUNTIF(B1:B2,">=20")', "1", "n"),
            ("C3", "B1<B2", "1", "b")]:
        cell = sheet.find(f".//{{*}}c[@r='{at}']")
        if (cell is None or cell.findtext("{*}f") != formula
                or cell.findtext("{*}v") != value or cell.get("t", "n") != kind):
            raise ValueError(f"wrong formula or cache at {at}: {XML.tostring(sheet)[:1300]!r}")
    csv = b"Morning,18,OK\r\nEvening,24,1\r\nTotal,42,TRUE\r\n"
    saved("Sheet-001.csv", export=True, expected=csv)

    click(450, 32)
    type_text("North Harbor\nDaily report")
    key("ctrl", "m")
    tool(5)
    type_text("42 departures\nMorning   18\nEvening   24")
    deck = saved("Slides-001.pptx")
    capture("slides")
    for path in ("ppt/slideLayouts/slideLayout1.xml", "ppt/slideMasters/slideMaster1.xml"):
        if slide_fields(part(deck, path)) != {("title", "0"): "", ("body", "1"): ""}:
            raise ValueError(f"missing or non-empty placeholder in {path}")
    for n, title, body in [(1, "North Harbor", "Daily report"),
                           (2, "42 departures", "Morning   18\nEvening   24")]:
        fields = slide_fields(part(deck, f"ppt/slides/slide{n}.xml"))
        if fields != {("title", "0"): title, ("body", "1"): body}:
            raise ValueError(f"wrong slide {n} fields {fields!r}")
    tool(0)
    tool(7)
    for i, color in [(1, b"\x15\x57\xbe"), (2, b"\x13\x23\x39")]:
        shot = capture(f"play-{i}")
        x, y = xy(100, 430)
        offset = 3 * (shot[0] * y + x)
        if shot[2][offset:offset+3] != color:
            raise RuntimeError(f"wrong presentation page {i}")
        key("right" if i == 1 else "esc")

    def reopen(extension, name, expected_windows):
        key("alt", "f4")
        gui["wait_for_gui_cycles"](serial, 2)
        key("ctrl", "shift", "n")
        gui["wait_for_gui_cycles"](serial, 1)
        key("ctrl", "f")
        key("ctrl", "a")
        type_text(extension)
        capture("explorer" if expected_windows == 2 else "find-" + extension)
        key("ret")
        mounted(name)
        if serial.read_text(errors="replace").count("native window opened office") != expected_windows:
            raise RuntimeError("expected a fresh window from Files for " + extension)

    reopen("xlsx", "reopened", 2)
    saved("Sheet-002.csv", export=True, expected=csv)
    reopen("pptx", "slides-reopened", 3)
    saved("Slides-001.txt", export=True,
          expected=b"North Harbor\nDaily report\n\n42 departures\nMorning   18\nEvening   24")
    saved("Slides-002.pptx", expected=deck)
    key("alt", "f4")
    until = time.monotonic() + 60
    while True:
        codes = re.findall(r"desktop job office exit=(\d+)", serial.read_text(errors="replace"))
        if codes == ["0", "0", "0"]:
            break
        if any(c != "0" for c in codes) or time.monotonic() > until:
            raise RuntimeError(f"expected three clean exits, got {codes}")
        time.sleep(0.25)
    print("OFFICE_EDITORS_PASS", flush=True)


if __name__ == "__main__":
    run(arguments(__doc__).parse_args(), exercise, memory_mib=1024, cpus=3)
