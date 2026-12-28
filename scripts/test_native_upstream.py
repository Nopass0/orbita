"""The guest must prove direct execution of every upstream command."""
from pathlib import Path
import runpy
import sys
import unittest

sys.path.insert(0, str(Path(__file__).parent))
upstream = runpy.run_path(str(Path(__file__).with_name("qemu-compat-upstream.py")))
check = upstream["check_native"]


class DirectLaunchTests(unittest.TestCase):
    def setUp(self):
        self.cases = upstream["CASES"]["xxd"]
        self.assertEqual([name for name, _, _ in self.cases],
                         ["columns", "decoded", "tail", "middle", "denied"])
        self.rows = [
            f"native: Windows ring3 pid={n} calls=12 exit={code} load_ms=9 run_ms=18 "
            "peak_threads=1 unknown=0\r\n"
            for n, code in enumerate((0, 0, 0, 0, 0, 0, 0, 0, 2, 2), 1)
        ]
        self.log = "UEFI entry reached\n" + "".join(self.rows)

    def test_requires_redirected_and_interactive_result_and_exit_status(self):
        records = check(self.log, self.cases)
        self.assertEqual(len(records), 10)
        self.assertEqual(records[-1], (10, 12, 2, 9, 18))
        for i in (4, 6):
            with self.subTest(missing=i), self.assertRaises(RuntimeError):
                check(self.log.replace("".join(self.rows[i:i + 2]), ""), self.cases)
        for bad in (self.log.replace("exit=2", "exit=0"), self.log + self.rows[0],
                    self.log.replace("unknown=0", "unknown=1"), "".join(self.rows[:-1])):
            with self.assertRaises(RuntimeError):
                check(bad, self.cases)

    def test_rejects_replayed_process_or_interpreter(self):
        for bad in (self.log.replace("pid=2", "pid=1"), self.log.replace("calls=12", "calls=0"),
                    self.log + "compat offloaded to AP worker"):
            with self.assertRaises(RuntimeError):
                check(bad, self.cases)

    def test_import_changes_only_the_executable(self):
        for profile in upstream["CASES"]:
            commands = upstream["commands"]
            raw, data = commands(profile, False), commands(profile, True)
            self.assertEqual(len(raw), len(data))
            for (name, old, status), (label, new, code) in zip(raw, data):
                self.assertEqual((name, status), (label, code))
                self.assertIn(".orbimg", new)
                if profile == "gunzip":
                    self.assertEqual(new, old)
                    self.assertEqual(new.split().count("gunzip.orbimg"), 1)
                else:
                    self.assertEqual(new.replace(".orbimg", ".exe"), old)
        with self.assertRaises(RuntimeError):
            check(self.log, self.cases, "Linux")
