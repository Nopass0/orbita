"""The cross-platform pipe test must verify every process and byte."""
from pathlib import Path
import runpy
import sys
import unittest

sys.path.insert(0, str(Path(__file__).parent))
probe = runpy.run_path(str(Path(__file__).with_name("qemu-native-streams.py")))


class StreamProof(unittest.TestCase):
    def setUp(self):
        self.log = ("Orbita OS: UEFI entry reached\n"
                    "native: ORBIMG command pid=8 bytes=12345 sdk=0 network=offline exit=0 "
                    "calls=84 timers=2 enosys=0 stdout=7 stderr=0 elapsed_ms=31\r\n"
                    "native: ORBIMG console bytes=5678 regions=3\r\n"
                    "native: Windows ring3 pid=9 calls=10 exit=0 load_ms=9 run_ms=5 peak_threads=1 unknown=0\n"
                    "native: ORBIMG streams stdout=15 stderr=0\r\n")
        self.sizes = {"cat": 12345, "xxd-win": 5678}
        self.done = [("mixed", probe["UPPER"])]

    def test_short_names_keep_two_different_cat_paths_and_both_windows_names(self):
        forms = {name: probe["short_command"](line) for name, (line, _, _) in probe["CASES"].items()}
        self.assertEqual(forms["exact"], "cat hex | xxd-win -r -p | run cat")
        self.assertEqual(forms["mixed"], "run cat < bytes | xxd-win -p -u")
        self.assertEqual(forms["make"], "make2compdb --version")
        self.assertEqual(forms["config"], "pkg-config --modversion pkg-config")
        self.assertFalse(any(".orbimg" in line for line in forms.values()))

    def test_requires_native_pid_platform_status_size_and_closed_streams_in_order(self):
        check = probe["check"]
        rows = check(self.log, self.done, self.sizes)
        self.assertEqual([(r["name"], r["elapsed_ms"]) for r in rows], [("cat", 31), ("xxd-win", 14)])
        for old, new in [
            ("pid=9", "pid=8"), ("Windows", "Linux"), ("exit=0", "exit=1"),
            ("stdout=15", "stdout=16"), ("stderr=0", "stderr=1"), ("bytes=5678", "bytes=5679"),
            ("sdk=0", "sdk=1"), ("network=offline", "network=tcp"), ("regions=3", "regions=0"),
            ("unknown=0", "unknown=1"), ("enosys=0", "enosys=1"), ("calls=84", "calls=0"),
        ]:
            with self.assertRaises(ValueError):
                check(self.log.replace(old, new), self.done, self.sizes)
        for log in (self.log + self.log, self.log.split("native: ORBIMG streams")[0],
                    self.log + "native: unexpected\n", self.log + "native stderr: err\n",
                    self.log + "PANIC:", self.log + "[app] elf:", self.log + "compat offloaded"):
            with self.assertRaises(ValueError):
                check(log, self.done, self.sizes)

    def test_rejects_replaced_utf8_or_truncated_nuls(self):
        done = [("bytes", probe["RAW"])]
        log = self.log.partition("native: ORBIMG console")[2]
        log = "UEFI entry reached\nnative: ORBIMG console" + log.replace("stdout=15", "stdout=7")
        check = probe["check"]
        check(log, done, self.sizes)
        for data in (probe["RAW"].lstrip(b"\0"), probe["RAW"].decode(errors="replace").encode(), b"\x00" * 7):
            with self.assertRaises(ValueError):
                check(log, [("bytes", data)], self.sizes)


if __name__ == "__main__":
    unittest.main()
