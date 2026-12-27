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
    sheet["D4"] = "=SUM(D2:D3)"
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
    require(s["D4"].value == "=SUM(D2:D3)", "lost formula")
    result = load_workbook(path, data_only=True).active
    require([result[f"D{i}"].value for i in [2, 3, 4]] == [42, 30, 72], "wrong cached values")


def check_slides(path):
    deck = Presentation(path)
    require(len(deck.slides) == 2, "wrong slide count")
    for slide, wanted in zip(deck.slides, [["Берег", "Северная гавань\nЮжная гавань"],
                                           ["За неделю", "72 пассажира"]], strict=True):
        texts = [s.text for s in slide.shapes if s.has_text_frame and s.text]
        require(texts == wanted, f"slide changed {texts!r}")
        require(slide.slide_layout.slide_master is not None, "lost layout")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exchange", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    sample_files(args.out)
    for ext, verify in (("docx", check_text), ("xlsx", check_table), ("pptx", check_slides)):
        source = args.out / f"coast.{ext}"
        dest = args.out / f"orbita.{ext}"
        before = source.read_bytes()
        subprocess.run([args.exchange.resolve(), source, dest], check=True, timeout=30)
        require(before == source.read_bytes(), "input was modified")
        with ZipFile(dest) as archive:
            require(archive.testzip() is None, "member CRC mismatch")
        verify(dest)
        print(f"OFFICE_INTEROP_PASS {ext} {dest.stat().st_size} bytes", flush=True)


if __name__ == "__main__":
    main()
