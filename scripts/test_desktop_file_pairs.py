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

from desktop_file_pairs import ORDERS, mapping, measure, summary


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
                self.assertTrue({"command-root", "command-fixed", "command-image",
                                 "orbita-mm/compact-fixed", "orbita-mm/console-image"} <= active)
                self.assertTrue({"command-source", "embedded-source", "orbita-shell/source-plan",
                                 "orbita-compat/source-high-page"} <= active)
                self.assertFalse(active & {"test-v2-stack-profile", "test-kit", "test-v2-root",
                                           "test-v2-fixed", "test-v2-image"})
        policies = {"command-root", "command-fixed", "command-image"}
        for phase in ("root", "fixed", "image"):
            with self.subTest(phase=phase):
                production = enabled("command-" + phase)
                measured = enabled("test-v2-" + phase)
                self.assertFalse(production & {"test-kit", "test-v2-stack-profile", "command-stack"})
                self.assertEqual(production & policies, measured & policies)
                self.assertTrue({"test-v2-stack-profile", "test-kit"} <= measured)
        self.assertTrue(policies <= enabled("command-image"))
        source = enabled("command-source")
        self.assertTrue({"embedded-source", "command-root", "orbita-compat/source-high-page",
                         "orbita-shell/source-plan"} <= source)
        self.assertFalse(source & {"test-kit", "desktop-usb-files", "desktop-source-window",
                                   "desktop-source-reader-root", "orbita-compat/source-window"})
        self.assertTrue({"embedded-source", "test-kit"} <= enabled("test-source-embedded"))
        self.assertFalse({"command-source", "command-root", "orbita-compat/source-high-page"}
                         & enabled("test-source-embedded"))
        self.assertNotIn("test-kit", enabled("embedded-source"))
        self.assertFalse(enabled("test-v2-stack") & policies)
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

    def test_image_profiles_keep_both_stacks_equal(self):
        rows = []
        for n, mode, record in self.rows:
            for row in record.values():
                row.update(initial_bytes=32768, committed_bytes=32768)
            rows.append((n, "baseline" if mode == "eager" else "compact", record))
        result = summary(rows, image=True)
        self.assertEqual(result["Linux"]["setup_us"]["compact_minus_baseline"], [-1, -2, -3, -4])
        self.assertEqual(result["Windows"]["install_us"]["median"]["baseline"], 90)
        with self.assertRaises(ValueError):
            summary(rows)
        rows[0][2]["Linux"].update(initial_bytes=2 << 20, committed_bytes=2 << 20)
        with self.assertRaisesRegex(ValueError, "inconsistent"):
            summary(rows, image=True)

    def windows_rows(self):
        rows = []
        for n, mode, record in self.rows:
            for row in record.values():
                row.update(initial_bytes=32768, committed_bytes=32768, pid=1)
            record["Windows"]["after_reboot"] = True
            record["boots"] = 2
            rows.append((n, "baseline" if mode == "eager" else "compact", record))
        return rows

    def test_both_programs_must_be_first_on_their_own_boot(self):
        rows = self.windows_rows()
        result = summary(rows, image=True, windows_first=True)
        self.assertEqual(result["Windows"]["setup_us"]["compact_minus_baseline"], [-1, -2, -3, -4])
        with self.assertRaisesRegex(ValueError, "requires both"):
            summary(rows, windows_first=True)
        with self.assertRaises(ValueError):
            summary(rows, image=True)
        standard = rows[0][2]
        for row, key, bad in [(standard, "boots", 1),
                              (standard["Windows"], "after_reboot", False),
                              (standard["Windows"], "pid", 2),
                              (standard["Linux"], "pid", 2)]:
            with self.subTest(key=key, row=row):
                with patch.dict(row, {key: bad}), self.assertRaisesRegex(ValueError, "first command"):
                    summary(rows, image=True, windows_first=True)
        standard["Linux"]["after_reboot"] = True
        with self.assertRaises(ValueError):
            summary(rows, image=True, windows_first=True)

    def test_first_windows_rejects_mixed_or_unexpected_image_logs(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            args = Namespace(out=root / "report", windows_first=True)
            for key in ("baseline", "compact", "plain", "probe"):
                path = root / key
                path.write_text(key)
                setattr(args, key, path)
            rows = self.windows_rows()
            pe = "native: Windows ring3 pid=1 calls=33 exit=0\n"

            def guest(command, **kwargs):
                if command[0] == "bash":
                    return
                self.assertEqual(command.count("--reboot"), 1)
                self.assertIn("plain-demand", command)
                dest = command[command.index("--out") + 1]
                self.assertEqual(dest.name, "1-baseline")
                dest.mkdir()
                (dest / "desktop-files.json").write_text(json.dumps(rows[0][2]))
                (dest / "serial.log").write_text("native: Linux ring3 pid=1 calls=13 exit=0\n")
                (dest / "reboot.log").write_text(bad_log)

            for n, bad_log in enumerate(["", pe + pe, pe + "native: Linux ring3 pid=2",
                                         pe + "v2-image: pid=1", pe.replace("pid=1", "pid=2")]):
                args.out = root / f"bad-{n}"
                with patch("desktop_file_pairs.subprocess.run", side_effect=guest):
                    with self.assertRaises(ValueError):
                        measure(args)
                self.assertFalse((args.out / "cold.json").exists())
                self.assertFalse((args.out / "comparison.json").exists())

    def test_image_installation_must_match_the_linux_process_and_program(self):
        command = ("native: ORBIMG console bytes=1787 regions=3\n"
                   "v2-stack: pid=1 initial_bytes=32768 committed_bytes=425984 faults=2\n")
        root = ("v2-root: pid=1 tables=3 supervisor_2m=8 fixed=1\n"
                "v2-fixed: pid=1 tables=1 shadows=512\n"
                "v2-image: pid=1 regions=3 pages=4 image_flushes=1\n")
        returned = "native: Linux ring3 pid=1 calls=32 exit=0\n"
        log = command + root + returned
        row = dict(pid=1)
        mapping(command + returned, row, False)
        self.assertEqual(row, dict(pid=1))
        mapping(log, row, True)
        self.assertEqual(row, dict(pid=1, fixed_shadows=512, image_pages=4, image_regions=3))
        with self.assertRaises(ValueError):
            mapping(log, row, False)
        for bad in [command + returned, command + root + root + returned, root, command + root,
                    log.replace("regions=3 pages", "regions=2 pages"),
                    log.replace("shadows=512", "shadows=513"),
                    log.replace("image_flushes=1", "image_flushes=2"),
                    log.replace("image: pid=1", "image: pid=2"),
                    log.replace("pages=4", "pages=2"), log.replace("pages=4", "pages=513"),
                    log.replace("native: Linux", "native: Windows")]:
            with self.assertRaises(ValueError):
                mapping(bad, row, True)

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
