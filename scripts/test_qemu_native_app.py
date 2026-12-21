"""Host checks for differential files-window smoke traces."""
from pathlib import Path
import runpy
import unittest


native = runpy.run_path(str(Path(__file__).with_name("qemu-native-app.py")))
file_entry = native["file_entry"]


class FileEntryTests(unittest.TestCase):
    def test_home_folder_precedes_the_seeded_note(self):
        log = ("desktop: label updated entry0 user/\n"
               "desktop: label updated entry1 hello-note.txt\n")
        self.assertEqual(file_entry(log, "hello-note.txt"), (981.5, 504.0))
        self.assertIsNone(file_entry(log, "hello-note"))

    def test_page_change_replaces_old_slots_but_retains_unchanged_labels(self):
        first = ("desktop: label updated entry4 home/\n"
                 "desktop: label updated entry0 apps/\n")
        self.assertEqual(file_entry(first, "home/"), (818.5, 568.0))
        next_page = first + "desktop: label updated entry4 readme.txt\n"
        self.assertIsNone(file_entry(next_page, "home/"))
        self.assertEqual(file_entry(next_page, "readme.txt"), (818.5, 568.0))
        self.assertEqual(file_entry(next_page, "apps/"), (818.5, 504.0))


if __name__ == "__main__":
    unittest.main()
