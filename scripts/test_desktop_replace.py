"""Check assertions for the optional desktop replacement guest fixture."""
from pathlib import Path
import runpy
import struct
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).parent))
probe = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-replace.py")))
from orbita_disk import create


class DesktopReplaceTest(unittest.TestCase):
    seed = b"0123456789abcdef"

    def test_only_three_complete_independent_native_commands_count(self):
        log = "Orbita OS: UEFI entry reached\n"
        for i, (_, report) in enumerate(probe["PHASES"], 1):
            log += (f"native: ORBIMG command pid={i} bytes=310 sdk=0 network=offline exit=0 "
                    f"calls=80 timers=0 enosys=0 stdout={len(report)} stderr=0 elapsed_ms=11\r\n")
            self.assertEqual(len(probe["check"](log, 310, i)), i)
        for old, new in [("pid=2", "pid=1"), ("exit=0", "exit=65"), ("enosys=0", "enosys=1"),
                         ("bytes=310", "bytes=301"), ("stdout=", "stdout=3"), ("stderr=0", "stderr=1"),
                         ("network=offline", "network=other"), ("sdk=0", "sdk=2"),
                         ("calls=80", "calls=2"), ("Orbita OS:", "kernel fault")]:
            with self.subTest(old=old), self.assertRaises(ValueError):
                probe["check"](log.replace(old, new, 1), 310, 3)
        for extra in ["\nUEFI entry reached", "\nPANIC:", "\nnative: ORBIMG command "]:
            with self.subTest(extra=extra), self.assertRaises(ValueError):
                probe["check"](log + extra, 310, 3)

    def test_live_replacement_requires_its_own_report_and_a_new_file(self):
        phases = probe["UNLINKED"]
        log = "Orbita OS: UEFI entry reached\n"
        for i, (_, report) in enumerate(phases, 1):
            log += (f"native: ORBIMG command pid={i} bytes=310 sdk=0 network=offline exit=0 "
                    f"calls=80 timers=0 enosys=0 stdout={len(report)} stderr=0 elapsed_ms=11\r\n")
            rows = probe["check"](log, 310, i, phases)
        self.assertEqual(rows[-1]["phase"], "live")
        with self.assertRaises(ValueError):
            probe["check"](log, 310, 3)
        wanted = probe["expected"](self.seed, "live")
        self.assertEqual(wanted["sround"], b"fresh:" + self.seed + b"\n")
        self.assertEqual(wanted["snote"], wanted["scopy"])
        self.assertEqual(wanted["sfirst"], b"saved:" + self.seed + b"\n")
        self.assertNotIn("sretry", wanted)
        self.assertNotIn("sdraft", wanted)

    def test_expected_disk_copy_preserves_the_prior_version(self):
        expected = probe["expected"]
        first, second, last = [expected(self.seed, p) for p, _ in probe["PHASES"]]
        self.assertEqual(first["snote"], b"prior:0123456789abcdef\n")
        self.assertNotIn("sdraft", second)
        self.assertNotIn("sretry", last)
        self.assertEqual(second["snote"], last["sfirst"])
        self.assertEqual(last["snote"], last["scopy"])
        self.assertNotEqual(last["snote"], last["sfirst"])
        with self.assertRaises(ValueError):
            expected(self.seed + b"\n", "make")

    def test_reject_shared_blocks_missing_files_duplicate_names_and_stale_drafts(self):
        with tempfile.TemporaryDirectory() as tmp:
            disk = Path(tmp) / "disk.img"
            create(disk, 1)
            wanted = probe["expected"](self.seed, "busy")
            header = disk.read_bytes()[:36]
            table = struct.unpack_from("<I", header, 24)[0] * 512

            def inode(slot, name, block, parent=2, kind=0):
                with disk.open("r+b") as stream:
                    stream.seek(table + 128 * slot)
                    stream.write(struct.pack("<III56sII", bool(name), len(wanted.get(name, b"")),
                                             block, name.encode(), kind, parent))

            inode(1, "home", 0, parent=0, kind=1)
            inode(2, "user", 0, parent=1, kind=1)
            for i, name in enumerate(wanted, 3):
                inode(i, name, 100 + i)
            directory = probe["directory"]
            self.assertEqual(directory(disk, wanted)["snote"]["slot"], 4)
            for slot, name, block in [(7, "sretry", 107), (7, "snote", 107),
                                      (7, "", 0), (5, "scopy", 104), (5, "scopy", 2), (5, "", 0)]:
                inode(slot, name, block)
                if slot == 7 and not name:
                    self.assertEqual(len(directory(disk, wanted)), 4)
                    continue
                with self.subTest(name=name, block=block), self.assertRaises(ValueError):
                    directory(disk, wanted)


if __name__ == "__main__":
    unittest.main()
