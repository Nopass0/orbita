"""Check sample identity, matching and cold-process timing summaries."""
from argparse import Namespace
import json
from pathlib import Path
import tempfile
import tomllib
import subprocess
import unittest
from unittest.mock import patch

import gui_fixture

from desktop_file_pairs import ORDERS, measure, summary


class StackProfiles(unittest.TestCase):
    def test_release_boot_paths_and_paired_control(self):
        root = Path(__file__).resolve().parents[1]
        with (root / "crates/orbita-kernel/Cargo.toml").open("rb") as source:
            features = tomllib.load(source)["features"]

        def enabled(name):
            result = set()
            pending = [name]
            while pending:
                item = pending.pop()
                if item not in result:
                    pending.extend(features.get(item, []))
                    result.add(item)
            return result

        for mode in ("default", "installed", "live-usb-ram-only", "desktop-usb-release",
                     "desktop-usb-telegram", "live-telegram"):
            with self.subTest(mode=mode):
                active = enabled(mode)
                self.assertIn("command-stack", active)
                self.assertIn("orbita-arch-x86_64/stack-stop", active)
                self.assertFalse(active & {"test-v2-stack-profile", "test-kit"})
        self.assertNotIn("command-stack", enabled("test-v2-stack-profile"))
        self.assertIn("command-stack", enabled("test-v2-stack"))
        self.assertIn("test-v2-stack-profile", enabled("test-v2-stack"))


class Boot(unittest.TestCase):
    @patch("gui_fixture.subprocess.run")
    def test_recheck_kvm_before_second_guest_only(self, run):
        gui_fixture.recheck_kvm("tcg", 1)
        gui_fixture.recheck_kvm("kvm", 0)
        run.assert_not_called()
        gui_fixture.recheck_kvm("kvm", 1)
        check = Path(gui_fixture.__file__).resolve().with_name("qemu-ci-cpu.sh")
        run.assert_called_once_with(["bash", check, "kvm"], check=True)
        run.side_effect = subprocess.CalledProcessError(1, "kvm")
        with self.assertRaises(subprocess.CalledProcessError):
            gui_fixture.recheck_kvm("kvm", 1)


class ColdPairs(unittest.TestCase):
    def setUp(self):
        self.rows = []
        for n, order in enumerate(ORDERS, 1):
            for mode in order:
                size = 32768 if mode == "demand" else 2 << 20
                setup = 100 * n + (n if mode == "eager" else 0)
                common = dict(initial_bytes=size, committed_bytes=size, faults=0, exit=0,
                              setup_us=setup, install_us=90, run_ms=1, load_ms=0)
                windows = dict(common, calls=33, checked_arguments=True,
                               direct=True, source="/pkg/winhome.exe",
                               sent_arguments=[f"{len(self.rows):016x}", "two words", "two\twords", ""])
                self.rows.append((n, mode, dict(Linux=dict(common, calls=13), Windows=windows)))

    def test_interrupted_reboot_preserves_timings_but_not_full_report(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            args = Namespace(out=root / "report")
            for key in ("eager", "demand", "plain", "probe"):
                path = root / key
                path.write_text(key)
                setattr(args, key, path)
            rows = iter(self.rows)

            def guest(command, **kwargs):
                if command[0] == "bash":
                    return
                if "--reboot" in command:
                    raise subprocess.CalledProcessError(1, command)
                n, mode, result = next(rows)
                dest = command[command.index("--out") + 1]
                self.assertEqual(dest.name, f"{n}-{mode}")
                dest.mkdir()
                (dest / "desktop-files.json").write_text(json.dumps(result))

            with patch("desktop_file_pairs.subprocess.run", side_effect=guest):
                with self.assertRaises(subprocess.CalledProcessError):
                    measure(args)
            self.assertEqual(json.loads((args.out / "cold.json").read_text()), summary(self.rows))
            self.assertFalse((args.out / "comparison.json").exists())

    def test_sign_and_pairing(self):
        result = summary(self.rows)
        self.assertEqual(result["Windows"]["setup_us"]["demand_minus_eager"], [-1, -2, -3, -4])
        self.assertEqual(result["Linux"]["setup_us"]["median_difference"], -2.5)
        self.assertEqual(result["Windows"]["install_us"]["median"]["demand"], 90)

    def test_missing_or_reversed_pair(self):
        for rows in (self.rows[1:], self.rows[::-1], self.rows + self.rows[:1]):
            with self.assertRaises(ValueError):
                summary(rows)

    def test_reject_mismatched_work_stale_or_invalid_data(self):
        first = self.rows[0][2]["Windows"]
        row = self.rows[1][2]["Windows"]
        for key, value in (("exit", 1), ("calls", 30), ("faults", 1), ("initial_bytes", 0),
                           ("committed_bytes", 2 << 20), ("setup_us", 0), ("install_us", 101),
                           ("checked_arguments", False), ("direct", False),
                           ("source", "/pkg/winhome.orbimg"), ("sent_arguments", first["sent_arguments"])):
            with self.subTest(key=key):
                old, row[key] = row[key], value
                with self.assertRaises(ValueError):
                    summary(self.rows)
                row[key] = old


if __name__ == "__main__":
    unittest.main()
