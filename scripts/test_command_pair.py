"""Cold starts must use the same image and return the same program output."""
import json
from pathlib import Path
import tempfile
import unittest

from command_pair import BOOTS, compare


class CommandPair(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        output = b"Chromium 1.2.3.4\n"
        for name, mode in BOOTS:
            path = self.root / name
            path.mkdir()
            (path / "chromium.txt").write_bytes(output)
            row = dict(case="chromium", stdout=len(output), stderr=0, status=0, enosys=0, bytes=7 << 20,
                       prepare_ms=2, prepare_us=2100, run_ms=3, elapsed_ms=6,
                       acquisition=dict(cluster=14, read_us=4000, finish_us=1500, total_us=5500))
            if mode == "paged":
                row.update(prepare_us=875, prepare_ms=0, run_ms=4, elapsed_ms=5,
                           command_pages=dict(images=1, deferred=4 << 20, populated=1 << 20,
                                              reads=2, fetches=1))
            (path / "results.json").write_text(json.dumps([row]))

    def test_independent_phase_deltas(self):
        result = compare(self.root, "chromium")
        self.assertEqual([row["mode"] for row in result["boots"]], ["paged", "eager", "eager", "paged"])
        self.assertEqual(result["paged_minus_eager"],
                         dict(elapsed_ms=-1, run_ms=1, prepare_us=-1225,
                              acquire_us=0, read_us=0, finish_us=0))

    def test_reject_inconsistent_boot(self):
        for index, field, invalid in (
            (0, "prepare_ms", 3), (0, "elapsed_ms", 2), (0, "status", False),
            (1, "command_pages", {}), (2, "bytes", 8 << 20), (2, "enosys", 1),
            (3, "acquisition", None), (1, "acquisition.cluster", 15),
            (2, "acquisition.total_us", 5501), (3, "command_pages.fetches", -1),
            (3, "command_pages.images", 0), (0, "command_pages.populated", 17),
            (0, "command_pages.deferred", 5 << 20), (0, "command_pages.reads", 9999)
        ):
            with self.subTest(field=field):
                path = self.root / BOOTS[index][0] / "results.json"
                original = path.read_text()
                rows = json.loads(original)
                target = rows[0]
                if "." in field:
                    parent, field = field.split(".")
                    target = target[parent]
                target[field] = invalid
                path.write_text(json.dumps(rows))
                with self.assertRaises(ValueError):
                    compare(self.root, "chromium")
                path.write_text(original)

    def test_reject_output_change_and_multiple_processes(self):
        path = self.root / "third" / "chromium.txt"
        path.write_bytes(b"Chromium 1.2.3.5\n")
        with self.assertRaises(ValueError):
            compare(self.root, "chromium")
        path.write_bytes(b"Chromium 1.2.3.4\n")
        path = path.with_name("results.json")
        path.write_text(json.dumps(json.loads(path.read_text()) * 2))
        with self.assertRaises(ValueError):
            compare(self.root, "chromium")


if __name__ == "__main__":
    unittest.main()
