"""Host checks for differential files-window smoke traces."""
from pathlib import Path
import runpy
import unittest


native = runpy.run_path(str(Path(__file__).with_name("qemu-native-app.py")))
file_entry = native["file_entry"]
parallel = runpy.run_path(str(Path(__file__).with_name("qemu-parallel-ui.py")))
check_overlap = parallel["check_overlap"]


class SmpTests(unittest.TestCase):
    def test_ignore_partial_timing_while_serial_writer_is_active(self):
        line = ("gui timings backend=gop frame_samples=42 frame_p95_ms=12.05 "
                "input_samples=37 input_p95_ms=24.31")
        self.assertEqual(parallel["intervals"](line), [])
        self.assertEqual(parallel["intervals"](line + "\n" + line[:46]), [line])

    def test_overlap_requires_distinct_cpus_and_completed_preempted_tasks(self):
        log = ("desktop: ring3 overlap pid=3 apic=2 pid=4 apic=1 tsc=44123\n"
               "desktop job cpu-probe exit=0 slices=42 pid=3 ap_ticks=18\n"
               "desktop job cpu-probe exit=0 slices=54 pid=4 ap_ticks=30\n")
        self.assertIn("tsc=44123", check_overlap(log))
        for before, after in [("apic=2", "apic=1"), ("pid=3", "pid=4"),
                              ("44123", "0"), ("ap_ticks=18", "ap_ticks=0"),
                              ("exit=0", "exit=139")]:
            with self.assertRaises(AssertionError):
                check_overlap(log.replace(before, after))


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
