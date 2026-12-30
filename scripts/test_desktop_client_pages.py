import hashlib
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import desktop_client_pages as pages


def pin(data):
    return (len(data), hashlib.sha256(data).hexdigest())


class DesktopClientPages(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.program = Path(folder.name) / "Telegram"
        self.table = self.program.with_name("client.pages")
        first, last = bytes(range(256)) * 16, b"last-page"
        self.program.write_bytes(first + last)
        self.expected = b"".join(hashlib.sha256(block).digest() for block in (first, last))
        self.enterContext(patch.object(pages, "PROGRAM", pin(first + last)))
        self.enterContext(patch.object(pages, "TABLE", pin(self.expected)))

    def test_unpadded_tail_and_existing_destination(self):
        pages.publish(self.program, self.table)
        self.assertEqual(self.table.read_bytes(), self.expected)
        self.table.write_bytes(b"private")
        with self.assertRaises(FileExistsError):
            pages.publish(self.program, self.table)
        self.assertEqual(self.table.read_bytes(), b"private")

    def test_bad_program_and_table_publish_nothing(self):
        with patch.object(pages, "TABLE", pin(bytes(64))):
            with self.assertRaises(ValueError):
                pages.publish(self.program, self.table)
        self.assertFalse(self.table.exists())
        original = self.program.read_bytes()
        for data in (original[:-1], original + b"x", original[:-1] + b"z"):
            self.program.write_bytes(data)
            with self.assertRaises(ValueError):
                pages.publish(self.program, self.table)
            self.assertEqual(list(self.program.parent.iterdir()), [self.program])

    def test_refuses_symlink_and_directory(self):
        link = self.program.with_name("link")
        link.symlink_to(self.program)
        for path in (link, self.program.parent):
            with self.assertRaises(ValueError):
                pages.publish(path, self.table)
            self.assertFalse(self.table.exists())
