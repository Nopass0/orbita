"""Check both real transfer counts and both labels of each cold R128 pair."""
import hashlib
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, patch

import desktop_usb_r128 as pairs
from test_desktop_usb_groups import PREFIX, WORK, WIDE, large


def sample(wide):
    io = WORK.replace("commands=6", "commands=5").replace("reads=6", "reads=5") if wide else WORK
    data = ("r_reads=2 r_bytes=196608 r_max=131072 r_pages=48" if wide
            else "r_reads=3 r_bytes=196608 r_max=65536 r_pages=48")
    group = WIDE.replace("r_reads=2 r_bytes=122880 r_max=65536 r_pages=30", data)
    line = f"usb-r128: pid=2 mode={int(wide)} pairs={int(wide)} groups={int(wide)}\n"
    return PREFIX + io, group, line


def result(log, wide):
    size = large.API["CLIENT"]["SYSTEM"][0] + 360448
    return large.API["result"](large.BOOT, log, .4, size, run_button=True, full_system=True,
                               usb_profile=True, usb_work=True, usb_groups=True, usb_r128=True, wide=wide)


class WideData(unittest.TestCase):
    def test_published_page_bounds_match_all_small_and_wide_combinations(self):
        reachable = {(0, 0, 0)}
        for reads in range(1, 5):
            reachable = {(size + n, kept + k, wide + (n == 32)) for size, kept, wide in reachable
                         for n in (*range(1, 17), 32) for k in {1, n}}
            for n in range(reads, 32 * reads + 1):
                for k in range(reads, n + 1):
                    for wide in range(reads + 1):
                        self.assertEqual(pairs.possible(reads, n, k, wide), (n, k, wide) in reachable)
        self.assertTrue(pairs.possible(1 << 50, 32 << 50, 1 << 50, 1 << 50))

    def test_only_exact_data_counts_after_accepted_frame(self):
        for wide in [True, False]:
            start, sizes, line = sample(wide)
            text = start + sizes
            row = result(text + line, wide)
            self.assertEqual(row["guest_r128"]["pairs"], int(wide))
            with self.assertRaises(ValueError):
                large.API["cold"](large.BOOT + line)
            for wrong in (text, text + line * 2, text + line[:-1], text + " " + line,
                          start + line + sizes, text + sample(not wide)[2],
                          text + line.replace("pid=2", "pid=3"), text + line.rstrip() + " extra=0\n",
                          text + line.replace("groups=", "groups=1"),
                          text + line.replace("pairs=", "pairs=0"),
                          text.replace("rx_max=65536", "rx_max=131072") + line,
                          text.replace("r_max=", "r_max=2") + line,
                          text.replace("sectors=704", "sectors=703") + line,
                          text.replace("sectors=704", "sectors=769") + line):
                with self.assertRaises(ValueError, msg=wrong[-140:]):
                    result(wrong, wide)
            with self.assertRaises(ValueError):
                pairs.read(large.BOOT + line, text + line, row["guest_start"], row["guest_work"],
                           row["guest_groups"], expected=True, wide=wide)
            with self.assertRaises(ValueError):
                pairs.check(dict(row["guest_r128"], mode=wide), row["guest_start"], row["guest_work"],
                            row["guest_groups"], wide=wide)
            if wide:
                for impossible in (dict(pairs=0, groups=0), dict(pairs=2, groups=2)):
                    with self.assertRaises(ValueError):
                        pairs.check(dict(row["guest_r128"], **impossible), row["guest_start"],
                                    row["guest_work"], row["guest_groups"], wide=True)

    def test_matched_six_boot_pair_rejects_omitted_commands_or_lost_work(self):
        api = large.API
        self.assertEqual(api["control_policy"]("usb-r128"), "usb-work")
        with TemporaryDirectory() as folder, patch.dict(api["compare"].__globals__, review_frames=Mock()):
            root = Path(folder)
            for policy in pairs.POLICIES:
                (root / policy).write_bytes(policy.encode())
                wide = policy == "usb-r128"
                for rank, delay in zip(api["RANKS"], [-3, 2, 11], strict=True):
                    path = root / f"{rank}-{policy}"
                    path.mkdir()
                    row = result("".join(sample(wide)), wide)
                    row.update(sample=path.name, efi_sha256=hashlib.sha256(policy.encode()).hexdigest(),
                               device_read_operations_after_selection=40,
                               host_observed_ns=api["observed"](1, 20, 70 + delay * wide, 120, 150, 500, 590,
                                                               released=11))
                    (path / "results.json").write_text(json.dumps(row))
            args = root, "usb-r128", root / "usb-work", root / "usb-r128"
            report = api["compare"](*args, run_button=True, full_system=True)
            self.assertEqual(report["work_change"]["paired_median"]["commands"], -1)
            self.assertEqual(report["r128_change"]["paired_median"]["pairs"], 1)
            self.assertEqual(report["group_change"]["paired_median"]["r_reads"], -1)
            self.assertIn("r128", report["paired_spread"])
            for field in ("guest_r128", "guest_groups", "guest_work", "device_read_operations_after_selection"):
                (path / "results.json").write_text(json.dumps({k: v for k, v in row.items() if k != field}))
                with self.assertRaises(ValueError):
                    api["compare"](*args, run_button=True, full_system=True)
            row["device_reads_after_selection_bytes"] -= 512
            (path / "results.json").write_text(json.dumps(row))
            with self.assertRaises(ValueError):
                api["compare"](*args, run_button=True, full_system=True)
