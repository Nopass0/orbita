"""Test native Office input + output against three independent OOXML libraries.

Build sdk/office/examples/exchange.rs first. Only the test driver uses Python.
The test writes exclusively to a new directory, without launching a GUI.
"""
import argparse
from pathlib import Path
import subprocess
from zipfile import ZipFile

import docx
from docx.enum.text import WD_ALIGN_PARAGRAPH
from docx.shared import RGBColor
from openpyxl import Workbook, load_workbook
from pptx import Presentation
from pptx.enum.shapes import PP_PLACEHOLDER


# SpreadsheetML expressions and their independently expected cached values.
FORMULAS = {
    "D4": ("=SUM(D2:D3)", 72),
    "E2": ('=IF(D2>=40,"Север, ""готов""","Пауза")', 'Север, "готов"'),
    "E3": ("=IF(D3>=40,1/0,A3)", "Юг"),
    "E4": ('=COUNTIF(D2:D3,">=40")', 1),
    "F2": ("=D2>D3", True),
    "F3": ("=D2<=D3", False),
    "F4": ('=COUNTIF(A2:A3,"север")', 1),
    "G2": ('=IF(F2,"=Север & <вход>","")', "=Север & <вход>"),
    "G3": ("=IF(F3,D2/0,D3)", 30),
}


def require(condition, reason):
    if not condition:
        raise RuntimeError(reason)


def sample_files(folder):
    document = docx.Document()
    document.add_heading("Наблюдения за морем", 0)
    p = document.add_paragraph()
    p.alignment = WD_ALIGN_PARAGRAPH.RIGHT
    p.add_run("Глубина ").italic = True
    mark = p.add_run("6 м")
    mark.bold = True
    mark.font.color.rgb = RGBColor.from_string("1557BE")
    document.add_paragraph("Север & юг\tA < B\nКурс 42°")
    document.save(folder / "coast.docx")

    wb = Workbook()
    sheet = wb.active
    sheet.title = "Рейсы"
    sheet.append(["Причал", "Рейсы", "Пассажиры", "Всего"])
    sheet.append(["Север", 6, 7, "=B2*C2"])
    sheet.append(["Юг", 3, 10, "=B3*C3"])
    for address, (formula, _) in FORMULAS.items():
        sheet[address] = formula
    sheet["A6"] = "=B3"
    sheet["A6"].data_type = "s"
    wb.create_sheet("Архив")["AA12"] = True
    wb.save(folder / "coast.xlsx")

    deck = Presentation()
    for title, body in [("Берег", "Северная гавань\nЮжная гавань"),
                        ("За неделю", "72 пассажира")]:
        slide = deck.slides.add_slide(deck.slide_layouts[1])
        slide.shapes.title.text = title
        slide.placeholders[1].text = body
    deck.save(folder / "coast.pptx")


def check_text(path):
    paragraphs = docx.Document(path).paragraphs
    require(len(paragraphs) == 3, "missing or extra paragraphs")
    require(paragraphs[0].text == "Наблюдения за морем" and
            paragraphs[0].style.name == "Title", "lost heading")
    p = paragraphs[1]
    require(p.alignment == WD_ALIGN_PARAGRAPH.RIGHT, "lost alignment")
    require(p.text == "Глубина 6 м" and p.runs[0].italic and p.runs[1].bold and
            str(p.runs[1].font.color.rgb) == "1557BE", "lost formatting")
    require(paragraphs[2].text == "Север & юг\tA < B\nКурс 42°", "lost special characters")


def check_table(path):
    wb = load_workbook(path)
    require(wb.sheetnames == ["Рейсы", "Архив"], "lost sheets")
    require(wb["Архив"]["AA12"].value is True, "lost Boolean")
    s = wb.active
    require(s["A6"].value == "=B3" and s["A6"].data_type == "s", "string became a formula")
    result = load_workbook(path, data_only=True).active
    require([result[f"D{i}"].value for i in [2, 3]] == [42, 30], "wrong cached products")
    for address, (formula, expected) in FORMULAS.items():
        require(s[address].data_type == "f" and s[address].value == formula,
                f"changed expression in {address}")
        cell = result[address]
        kind = {bool: "b", int: "n", str: "s"}[type(expected)]
        require(cell.data_type == kind and cell.value == expected,
                f"wrong cached {address} value {cell.value!r}, type {cell.data_type}")


def check_fields(slide, title, body):
    layout = slide.slide_layout
    for part in (slide, layout, layout.slide_master):
        fields = [(s.placeholder_format.idx, s.placeholder_format.type)
                  for s in part.placeholders]
        require(sorted(fields) == [(0, PP_PLACEHOLDER.TITLE), (1, PP_PLACEHOLDER.BODY)],
                f"unexpected placeholders in {part.part.partname} {fields!r}")
    require(slide.shapes.title.text == title and slide.placeholders[1].text == body,
            f"wrong title or body in {slide.part.partname}")
    texts = [s.text for s in slide.shapes if s.has_text_frame and s.text]
    require(texts == [t for t in (title, body) if t], f"slide changed {texts!r}")


def check_slides(path):
    deck = Presentation(path)
    require(len(deck.slides) == 2, "wrong slide count")
    for slide, wanted in zip(deck.slides, [["Берег", "Северная гавань\nЮжная гавань"],
                                           ["За неделю", "72 пассажира"]], strict=True):
        check_fields(slide, *wanted)


def exchange_file(exchange, source, dest):
    before = source.read_bytes()
    subprocess.run([exchange.resolve(), source, dest], check=True, timeout=30)
    require(before == source.read_bytes(), "input was modified")
    with ZipFile(dest) as archive:
        require(archive.testzip() is None, "member CRC mismatch")


def edit_slides(exchange, folder):
    def geometry(shape):
        return shape.left, shape.top, shape.width, shape.height

    deck = Presentation(folder / "orbita.pptx")
    first = deck.slides[0]
    first.shapes.title.name = "Заголовок"
    first.shapes.title.text = "Ветер & волны"
    fresh = deck.slides.add_slide(first.slide_layout)
    check_fields(fresh, "", "")
    for idx in (0, 1):
        inherited = geometry(fresh.placeholders[idx])
        require(inherited == geometry(first.placeholders[idx]) and all(inherited),
                f"new placeholder {idx} lost its position or size")
    fresh.placeholders[1].text = "Утро\n\nВечер"
    src = folder / "edited.pptx"
    dest = folder / "reopened.pptx"
    deck.save(src)
    exchange_file(exchange, src, dest)
    reopened = Presentation(dest)
    for slide, wanted in zip(reopened.slides, [("Ветер & волны", "Северная гавань\nЮжная гавань"),
                                               ("За неделю", "72 пассажира"),
                                               ("", "Утро\n\nВечер")], strict=True):
        check_fields(slide, *wanted)
    print("OFFICE_PPTX_EDIT_PASS 3 slides, renamed title and new slide from layout")


def check_guest(folder):
    """Independently reopen the exact bytes saved by scripts/qemu-office.py."""
    document = docx.Document(folder / "Document-001.docx")
    paragraphs = document.paragraphs
    require([p.text for p in paragraphs] == ["North Harbor", "Daily report",
                                              "Morning and evening departures"],
            "guest DOCX paragraph mismatch")
    require(paragraphs[0].style.name == "Title", "guest DOCX title style missing")
    require(paragraphs[1].runs[0].bold, "guest DOCX emphasis missing")
    print("GUEST_DOCX_PASS 3 paragraphs, Title, bold run")
    path = folder / "Workbook-001.xlsx"
    values = load_workbook(path, data_only=True).active
    require(list(values.values) == [("Morning", 18, "OK"), ("Evening", 24, 1), ("Total", 42, True)],
            "wrong guest XLSX values")
    cells = load_workbook(path).active
    for address, formula, kind in [
            ("B3", "=SUM(B1:B2)", "n"), ("C1", '=IF(B1<B2,"OK",1/0)', "s"),
            ("C2", '=COUNTIF(B1:B2,">=20")', "n"), ("C3", "=B1<B2", "b")]:
        require(cells[address].value == formula, f"wrong guest formula at {address}")
        require(values[address].data_type == kind, f"wrong guest cache type at {address}")
        print(f"GUEST_XLSX_PASS {address} {formula} -> {values[address].value}")
    deck = Presentation(folder / "Slides-001.pptx")
    require(len(deck.slides) == 2, "wrong guest PPTX slide count")
    for slide, wanted in zip(deck.slides, [["North Harbor", "Daily report"],
                                           ["42 departures", "Morning   18\nEvening   24"]],
                             strict=True):
        check_fields(slide, *wanted)
    print("GUEST_PPTX_PASS 2 slides, title and body on slides, layout and master")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--guest", type=Path, help="directory produced by qemu-office.py")
    mode.add_argument("--exchange", type=Path)
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()
    if args.guest:
        if args.out:
            parser.error("--guest reads an existing directory")
        return check_guest(args.guest)
    if not args.out:
        parser.error("--exchange requires --out")
    args.out.mkdir(parents=True, exist_ok=False)
    sample_files(args.out)
    for ext, verify in (("docx", check_text), ("xlsx", check_table), ("pptx", check_slides)):
        source = args.out / f"coast.{ext}"
        dest = args.out / f"orbita.{ext}"
        exchange_file(args.exchange, source, dest)
        verify(dest)
        print(f"OFFICE_INTEROP_PASS {ext} {dest.stat().st_size} bytes", flush=True)
    edit_slides(args.exchange, args.out)


if __name__ == "__main__":
    main()
