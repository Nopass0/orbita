"""Offline checks using synthetic paints and inert bytes only."""
import hashlib
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase, main
from unittest.mock import patch

import web_archive as archive
from web_actions import viewport


def image(mobile, *, wheel=False, stacked=False, stage="page"):
    width, height = (480, 1040) if mobile else (1920, 1080)
    frame = (width, height, bytearray(b"\xff" * (3*width*height)))
    x, y, w, h = viewport(frame)

    def fill(left, top, columns, rows, rgb):
        for row in range(top, top+rows):
            i = 3*(width*row+left)
            frame[2][i:i+3*columns] = bytes(rgb)*columns

    left = x + (23 if mobile else 38)
    color = (127, 175, 202)
    if stacked:
        fill(left+23, y+184, 253 if wheel else 157, 1, color)
        fill(left+6, y+175, 6, 2, color)
    else:
        fill(left+24, y+184, 197 if wheel else 70, 1, color)
        fill(left, y+206, 56 if wheel else 90, 1, color)
    accent = (38, 95, 237)
    if stage in ("progress", "ready", "menu") and not mobile:
        if stage == "progress":
            fill(x+w-79, y-35, 9, 12, (91, 134, 255))
        else:
            fill(x+w-82, y-38, 30, 30, (76, 195, 138))
            if stage == "menu":
                fill(x+w-350, y+5, 300, 190, (41, 44, 57))
    if stage in ("progress", "ready") and (mobile or wheel):
        inset = max(0, w-664)//2 + 6
        fill(x, y+h-69, w, 69, (27, 27, 27))
        if stage == "progress":
            fill(x+inset+55, y+h-17, 108, 3, accent)
        else:
            fill(x+w-inset-148, y+h-53, 105, 36, accent)
    if stage == "saved":
        fill(103 if mobile else 1610, 9 if mobile else 55, 252, 29, (13, 27, 45))
    return frame


class TestArchive(TestCase):
    def test_sdist_without_wheel_or_solid_document_match(self):
        self.assertIsNone(archive.release_link(image(True, wheel=True, stacked=True)))
        self.assertEqual(archive.release_link(image(True, stacked=True)), (32, 224))
        for phone in (True, False):
            self.assertIsNone(archive.release_link(image(phone, wheel=True)))
            self.assertEqual(archive.release_link(image(phone)), (32, 224) if phone else (529, 490))
            with self.assertRaises(ValueError):
                archive.release_link((352, 640, b""))

    def test_shelf_progress_and_save_are_distinct(self):
        for phone in (True, False):
            self.assertEqual(archive.shelf(image(phone)), (None, 0))
            self.assertEqual(archive.shelf(image(phone, wheel=True, stage="progress")), (None, 108))
            save, progress = archive.shelf(image(phone, wheel=True, stage="ready"))
            self.assertEqual(progress, 0)
            self.assertEqual(save[0], 384 if phone else 1168)
            self.assertEqual(archive.shelf(image(phone, wheel=True, stage="saved")), (None, 0))

    def test_only_chrome_can_enable_desktop_save(self):
        self.assertEqual(archive.desktop_button(image(False, stage="ready")), ((1314, 290), 0))
        self.assertEqual(archive.desktop_button(image(False, stage="progress")), (None, 108))
        frame = image(False)
        frame[2][3*1920*314:] = bytes([76, 195, 138])*1920*(1080-314)
        self.assertEqual(archive.desktop_button(frame), (None, 0))

    def scenario(self, phone, *, data=b"archive", stages=(), host="files.pythonhosted.org"):
        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            serial = out / "serial.log"
            serial.write_text(f"web-online: done 9 200 7 {host} binary/octet-stream\n")
            saves = ("ready",) if phone else ("ready", "ready", "menu", "menu")
            states = iter(stages or ("page", "page", "progress", *saves, "saved", "page"))
            keys, points = [], []

            def snap(path):
                path.touch()
                return image(phone, stage=next(states))

            def disk(path):
                self.assertEqual(path, "Загрузки/requests-2.34.2.tar.gz")
                return data

            with patch("web_archive.time.sleep"), patch.multiple(
                    archive, SIZE=7, SHA256=hashlib.sha256(b"archive").hexdigest()):
                report = archive.verify(out, snap, lambda *p: points.append(p), lambda: keys.append("scroll"),
                                        disk, serial, None if phone else lambda: keys.append("out"), keys.append)
            self.assertEqual(keys, ["scroll"] if phone else ["scroll", "out", "ret", "out"])
            self.assertEqual(len(points), 2)
            self.assertEqual(report["progress_pixels"], 108)
            self.assertGreater(report["notice_pixels"], 1200)
            self.assertEqual(report["page_changed_pixels"], 0)

    def test_success_requires_guest_bytes_progress_and_page(self):
        for phone in (True, False):
            self.scenario(phone)
        with self.assertRaisesRegex(RuntimeError, "disk bytes"):
            self.scenario(True, data=b"corrupt")
        with self.assertRaisesRegex(RuntimeError, "file response"):
            self.scenario(True, host="example.invalid")
        with self.assertRaisesRegex(RuntimeError, "progress"):
            self.scenario(True, stages=("page", "page", "ready", "saved", "page"))


if __name__ == "__main__":
    main()
