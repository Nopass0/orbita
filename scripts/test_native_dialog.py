"""Verify that a window answer resumes the same native process."""
from pathlib import Path
import runpy
import sys
import unittest

sys.path.insert(0, str(Path(__file__).parent))
check = runpy.run_path(str(Path(__file__).with_name("qemu-compat-window.py")))["check_dialog"]


class NativeDialogTests(unittest.TestCase):
    def setUp(self):
        self.park = "native: Windows dialog parked pid=9 calls=2 saved_bytes=4096\r\n"
        self.resume = "native: Windows dialog resumed pid=9 calls=2\r\n"
        self.exit = "native: Windows ring3 pid=9 calls=5 exit=2 load_ms=9 run_ms=3 peak_threads=1 unknown=0\r\n"
        self.log = self.park + self.resume + self.exit

    def test_requires_an_ordered_sequence_and_matching_status(self):
        check("", [])
        check(self.park, [], True)
        check(self.log, [2])
        other = self.log.replace("pid=9", "pid=10").replace("exit=2", "exit=0")
        check(self.log + other, [2, 0])
        for bad in (self.resume+self.park+self.exit, self.log.replace("exit=2", "exit=0"),
                    self.log+self.park, self.log+"compat offloaded to AP worker"):
            with self.assertRaises(RuntimeError):
                check(bad, [2])

    def test_rejects_replayed_process_state_and_duplicate_owners(self):
        for bad in (self.log.replace("pid=9", "pid=5", 1), self.log.replace("calls=2", "calls=1", 1),
                    self.log.replace("calls=5", "calls=2")):
            with self.assertRaises(RuntimeError):
                check(bad, [2])
        with self.assertRaises(RuntimeError):
            check(self.log*2, [2, 2])

    def test_win32_requires_both_hardware_entries_on_the_same_process(self):
        first = "native: PE32 ring3 pid=9 imports=4 calls=2\r\n"
        last = first.replace("calls=2", "calls=5")
        log = first + self.park + self.resume + last + self.exit
        check(first + self.park, [], True, x86=True)
        check(log, [2], x86=True)
        for bad in (self.log, first + self.log, log.replace("imports=4", "imports=0"),
                    log.replace("pid=9", "pid=6", 1), log.replace("calls=5", "calls=6", 1)):
            with self.assertRaises(RuntimeError):
                check(bad, [2], x86=True)
        with self.assertRaises(RuntimeError):
            check(log, [2])

    def test_modal_preview_reuses_the_original_owner_and_turn_numbers(self):
        wizard = runpy.run_path(str(Path(__file__).with_name("qemu-compat-window.py")))["check_wizard"]
        log = self.park + "native: USER32 command pid=9 turn=1 control=2\r\n" + self.resume
        done = log + self.exit.replace("exit=2", "exit=0")
        wizard(self.park, [], done=False)
        wizard(done, [2], done=True)
        for bad in (done.replace("turn=1", "turn=2"), done.replace("control=2", "control=3"),
                    done.replace("pid=9", "pid=8", 1), done.replace("calls=5", "calls=2"),
                    done.replace("exit=0", "exit=2"), done + self.resume):
            with self.assertRaises(RuntimeError):
                wizard(bad, [2], done=True)
