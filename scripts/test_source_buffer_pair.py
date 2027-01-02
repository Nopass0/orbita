"""Host-only tests for paired cold command measurements."""
from argparse import Namespace
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import source_buffer_pair as pair
import test_source_sbase as fixtures


def trace(policy, profile="demand"):
    """Complete cksum trial including both buffer owners, file, heap and frame markers."""
    log = fixtures.SbaseFirst.log(True)
    bit = int(profile == "demand")
    inline = int(policy == "inline")
    log = log.replace("v2-stack:", f"v2-brk: pid=2 pages=0 bytes=16 capacity=16 split={bit}\nv2-stack:")
    log = log.replace("native: Linux ring3 pid=1",
                      f"v2-files: pid=2 leader_us=11 mount_us=4 deferred={bit} pending={bit}\n"
                      f"v2-commit: pid=2 batches=1 pages=16 combined={bit}\nnative: Linux ring3 pid=1")
    log = log.replace("native: source console",
                      f"v2-buffers: pid=1 frames=7 tables=4 spans=0 inline={2*inline} heap={2-2*inline}\n"
                      "native: source console")
    return log.replace("native: source streams",
                       f"v2-buffers: pid=2 frames=15 tables=4 spans=4 inline={3*inline} heap={3-3*inline}\n"
                       "native: source streams")


class Pair(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        self.args = Namespace(efi=root / "heap", inline_efi=root / "inline", out=root / "proof",
                              cpu_accelerator="kvm", pkg=root / "pkg", command_files="demand", archives=root)
        self.args.efi.write_bytes(b"heap")
        self.args.inline_efi.write_bytes(b"inline")

    def test_layout_pair_verifies_both_observations_and_the_payload(self):
        case = fixtures.SbaseFirst.case()
        out = self.args.out
        out.mkdir()
        for profile in (None, "eager", "demand"):
            complete = fixtures.SbaseFirst.log(True) if profile is None else trace("heap", profile)
            log = "".join(line for line in complete.splitlines(True) if not line.startswith("v2-buffers:"))
            ordinary = "".join(line for line in log.splitlines(True)
                               if not line.startswith(("source-root:", "source-code:")))
            observations = []
            for policy, text, other in (("baseline", ordinary, log), ("both", log, ordinary)):
                result = pair.SBASE["first_metrics"](text, case, True, profile, reader_profile=policy)
                serial = out / "serial.log"
                serial.write_text(text)
                (out / "results.json").write_text(json.dumps(result, indent=2) + "\n")
                fixed, sample = pair.verify(out, case, profile, policy)
                observations.append(fixed)
                self.assertIn("output_sha256", fixed)
                for field in ("reader_prepare_us", "reader_run_us", "dispatch_to_entry_us",
                              "dispatch_to_terminal_us", "enter_to_present_us"):
                    self.assertEqual(sample[field], result[field])
                for bad in (other, text + "source-code: pid=2 sparse_rx_bytes=4096\n",
                            text.replace("ready_us=18400", "ready_us=18401")):
                    serial.write_text(bad)
                    with self.assertRaises(ValueError):
                        pair.verify(out, case, profile, policy)
            self.assertEqual(observations[0], observations[1])

    def test_layout_boot_order_and_standard_file_policy(self):
        self.args.layout_efi = self.args.inline_efi
        self.args.command_files = "standard"
        with self.assertRaises(ValueError):
            pair.compare(self.args)
        self.args.inline_efi = None
        boots = []

        def boot(args, exercise, *, seed, cpus):
            args.out.mkdir(parents=True)
            kw = exercise.keywords
            self.assertIsNone(kw["command_buffers"])
            self.assertIsNone(kw["command_files"])
            layout = kw["reader_profile"]
            self.assertEqual(args.efi, self.args.efi if layout == "baseline" else self.args.layout_efi)
            boots.append((kw["case"], layout))

        def verified(out, case, profile, policy):
            self.assertIsNone(profile)
            self.assertEqual(boots[-1], (case, policy))
            return {"command": case}, dict.fromkeys(pair.intervals(pair.LAYOUTS), len(boots))

        with patch.dict(pair.SBASE["DRIVER"], inspect=lambda pkg, embedded: None), \
                patch.dict(pair.SBASE, fixture=lambda archives, tool, root, first_command: tool), \
                patch.object(pair.gui_fixture, "run", boot), patch.object(pair, "verify", verified), \
                patch("subprocess.run"), patch("builtins.print"):
            pair.compare(self.args)
        self.assertEqual(boots, [(tool, layout) for _, tool, layout in pair.schedule(pair.LAYOUTS)])
        report = json.loads((self.args.out / "layout-pairs.json").read_text())
        self.assertEqual(len(boots), 18)
        for command in report["commands"].values():
            self.assertEqual([p["both_minus_baseline"]["dispatch_to_terminal_us"]
                              for p in command["pairs"]], [1, -1, 1])

    def test_live_and_complete_log_must_agree(self):
        case = fixtures.SbaseFirst.case()
        out = self.args.out
        out.mkdir()
        for policy in pair.POLICIES:
            for profile in ("eager", "demand"):
                log = trace(policy, profile)
                measured = pair.SBASE["first_metrics"](log, case, True, profile, policy)
                (out / "results.json").write_text(json.dumps(measured, indent=2) + "\n")
                serial = out / "serial.log"
                serial.write_text(log)
                fixed, sample = pair.verify(out, case, profile, policy)
                self.assertEqual([sample[k] for k in pair.INTERVALS[:5]], [300, 17500, 17700, 17900, 18000])
                self.assertTrue(fixed["verified_stdout"])
                self.assertEqual(sample["results_sha256"], pair.fingerprint(out / "results.json"))
                for bad in (log + "PANIC: late\n", log + "UEFI entry reached\n",
                            log.replace("frames=7", "frames=8"), log.replace("stdout=21", "stdout=22"),
                            log.replace("sample=2", "sample=3"), log.replace("submitted_us=18500", "submitted_us=18501")):
                    serial.write_text(bad)
                    with self.assertRaises(ValueError):
                        pair.verify(out, case, profile, policy)

    def test_reader_publication_requires_real_scratch_counts_and_matching_pid(self):
        case = fixtures.SbaseFirst.case()
        out = self.args.out
        out.mkdir()
        reference = None
        for policy in pair.LEAVES:
            joined = int(policy == "joined")
            marker = f"source-leaves: pid=1 joined={joined} root_us=1200 install_us=1500"
            reader = f"frames=7 tables=4 spans=0 inline={2-joined} heap=0"
            text = trace("inline").replace("frames=7 tables=4 spans=0 inline=2 heap=0",
                                             reader + "\n" + marker)
            parse = pair.SBASE["first_metrics"]
            result = parse(text, case, True, "demand", "inline", policy)
            self.assertEqual(result["reader_leaves"], policy)
            self.assertEqual(result["install_buffers"]["reader"]["inline"], 2-joined)
            self.assertEqual(result["install_buffers"]["command"]["inline"], 3)
            self.assertEqual((result["reader_root_us"], result["reader_install_us"]), (1200, 1500))
            serial = out / "serial.log"
            serial.write_text(text)
            (out / "results.json").write_text(json.dumps(result, indent=2) + "\n")
            fixed, row = pair.verify(out, case, "demand", policy)
            self.assertEqual(set(row), {"results_sha256", *pair.intervals(pair.LEAVES)})
            self.assertEqual(row["enter_to_present_us"], 18000)
            if reference is None:
                reference = fixed
            else:
                self.assertEqual(reference, fixed)
            with self.assertRaises(ValueError):
                parse(text, case, True, "demand", "inline")
            with self.assertRaises(ValueError):
                parse(text, case, True, "demand", "heap", policy)
            wrong = reader.replace(f"inline={2-joined}", f"inline={1+joined}")
            for invalid in (text + marker + "\n", text.replace(marker, ""),
                            text.replace(marker, marker.replace("pid=1", "pid=2")),
                            text.replace(marker, marker.replace(f"joined={joined}", f"joined={1-joined}")),
                            text.replace("root_us=1200", "root_us=7200"),
                            text.replace("install_us=1500", "install_us=-2"),
                            text.replace(marker, "other\n" + marker), text.replace(reader, wrong),
                            text.replace("tables=4", "tables=3"), text.replace("inline=3", "inline=2")):
                with self.subTest(policy=policy, invalid=invalid), self.assertRaises(ValueError):
                    parse(invalid, case, True, "demand", "inline", policy)
            serial.write_text(text.replace("install_us=1500", "install_us=1499"))
            with self.assertRaises(ValueError):
                pair.verify(out, case, "demand", policy)

    def test_reader_pair_changes_no_command_profile_and_keeps_all_eighteen_boots(self):
        args = self.args
        args.efi = args.efi.with_name("split")
        args.efi.write_bytes(b"split")
        args.joined_efi = args.efi.with_name("joined")
        args.joined_efi.write_bytes(b"joined")
        args.inline_efi = None
        launches = []

        def boot(guest, exercise, *, seed, cpus):
            guest.out.mkdir(parents=True)
            kw = exercise.keywords
            self.assertEqual((cpus, guest.cpu_accelerator, kw["command_image"], kw["command_files"],
                              kw["command_buffers"]), (1, "kvm", True, "demand", "inline"))
            self.assertEqual(guest.efi.name, kw["reader_leaves"])
            self.assertTrue(seed.startswith("seed-source-sbase-cold="))
            launches.append((kw["case"], kw["reader_leaves"]))

        def check(out, case, profile, policy):
            self.assertEqual((case, policy), launches[-1])
            return {"command": case}, dict.fromkeys(pair.intervals(pair.LEAVES), 10 if policy == "split" else 8)

        with patch.dict(pair.SBASE["DRIVER"], inspect=lambda pkg, embedded: self.assertTrue(embedded)), \
                patch.dict(pair.SBASE, fixture=lambda archives, tool, root, **kwargs: tool), \
                patch.object(pair.gui_fixture, "run", boot), patch.object(pair, "verify", check), \
                patch("subprocess.run") as cpu, patch("builtins.print"):
            pair.compare(args)
            self.assertEqual(cpu.call_count, 18)
            with self.assertRaises(FileExistsError):
                pair.compare(args)
        self.assertEqual(launches, [(tool, p) for _, tool, p in pair.schedule(pair.LEAVES)])
        results = json.loads((args.out / "reader-pairs.json").read_text())
        self.assertEqual(results["command_buffers"], "inline")
        self.assertEqual(set(results["kernel_sha256"]), set(pair.LEAVES))
        for tool in pair.TOOLS:
            self.assertEqual([p for t, p in launches if t == tool], ["split", "joined", "joined",
                                                                    "split", "split", "joined"])
            changes = results["commands"][tool]["median_joined_minus_split"]
            self.assertEqual(changes, dict.fromkeys(pair.intervals(pair.LEAVES), -2))

    def test_stack_pair_requires_real_growth_counts_and_unmodified_reader(self):
        case = fixtures.SbaseFirst.case()
        out = self.args.out
        out.mkdir()
        parse = pair.SBASE["first_metrics"]
        for profile in ("demand", "eager"):
            reference = None
            for stack in pair.STACKS:
                old = "initial_bytes=32768 committed_bytes=65536 faults=1"
                new = "initial_bytes=53248 committed_bytes=53248 faults=0"
                text = trace("inline", profile)
                if stack == "stack52":
                    text = text.replace(old, new).replace("frames=15", "frames=20")
                result = parse(text, case, True, profile, "inline", stack_trial=stack)
                self.assertEqual(result["stack_trial"], stack)
                self.assertEqual(result["reader_stack_bytes"], 8192)
                usage = tuple(result[k] for k in pair.STACK_USAGE)
                self.assertEqual(usage, (32768, 65536, 1) if stack == "stack32" else (53248, 53248, 0))
                self.assertEqual(result["install_buffers"]["command"]["frames"], 15 if stack == "stack32" else 20)
                (out / "results.json").write_text(json.dumps(result, indent=2) + "\n")
                (out / "serial.log").write_text(text)
                fixed, row = pair.verify(out, case, profile, stack)
                self.assertEqual(row["entry_to_return_us"], 200)
                self.assertEqual(row["enter_to_present_us"], 18000)
                if reference is None:
                    reference = fixed
                self.assertEqual(fixed, reference)
                bad = [
                    text.replace("frames=7", "frames=8"),
                    text.replace("inline=3", "inline=2"),
                    text.replace("faults=0", "faults=1") if stack == "stack52" else text.replace("faults=1", "faults=0"),
                    text.replace("frames=20", "frames=15") if stack == "stack52" else text.replace("frames=15", "frames=20"),
                    text.replace(new, old) if stack == "stack52" else text.replace(old, new),
                    text.replace("pid=2 initial_", "pid=1 initial_"),
                    text.replace("sample=2", "sample=1"),
                    text.replace("committed_bytes=", "committed_bytes=0"),
                ]
                for invalid in bad:
                    with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                        parse(invalid, case, True, profile, "inline", stack_trial=stack)
                for buffers, leaves, mode in (("heap", None, stack), ("inline", "split", stack),
                                              ("inline", None, "other"), ("inline", None, pair.STACKS[stack == "stack32"])):
                    with self.assertRaises(ValueError):
                        parse(text, case, True, profile, buffers, leaves, mode)
                (out / "serial.log").write_text(text.replace("install_us=4900", "install_us=4800"))
                with self.assertRaises(ValueError):
                    pair.verify(out, case, profile, stack)

    def test_stack_pair_reuses_only_input_and_preserves_intervals(self):
        args = self.args
        args.efi = args.efi.with_name("stack32")
        args.efi.write_bytes(b"stack32")
        args.stack_efi = args.efi.with_name("stack52")
        args.stack_efi.write_bytes(b"stack52")
        with self.assertRaises(ValueError):
            pair.compare(args)
        args.inline_efi = None
        launches = []

        def boot(guest, exercise, *, seed, cpus):
            guest.out.mkdir(parents=True)
            kw = exercise.keywords
            self.assertEqual((kw["command_files"], kw["command_buffers"], kw["reader_leaves"]),
                             ("demand", "inline", None))
            self.assertEqual((guest.efi.name, guest.cpu_accelerator, cpus), (kw["stack_trial"], "kvm", 1))
            self.assertTrue(seed.startswith("seed-source-sbase-cold="))
            launches.append((kw["case"], kw["stack_trial"]))

        def check(out, case, profile, policy):
            self.assertEqual((case, policy), launches[-1])
            return {"command": case}, dict.fromkeys(pair.intervals(pair.STACKS), 12 if policy == "stack32" else 8)

        with patch.dict(pair.SBASE["DRIVER"], inspect=lambda pkg, embedded: self.assertTrue(embedded)), \
                patch.dict(pair.SBASE, fixture=lambda archives, tool, root, **kwargs: tool), \
                patch.object(pair.gui_fixture, "run", boot), patch.object(pair, "verify", check), \
                patch("subprocess.run") as cpu, patch("builtins.print"):
            pair.compare(args)
            self.assertEqual(cpu.call_count, 18)
            with self.assertRaises(FileExistsError):
                pair.compare(args)
        self.assertEqual(launches, [(tool, p) for _, tool, p in pair.schedule(pair.STACKS)])
        results = json.loads((args.out / "stack-pairs.json").read_text())
        self.assertEqual(results["command_buffers"], "inline")
        self.assertEqual(set(results["kernel_sha256"]), set(pair.STACKS))
        for tool in pair.TOOLS:
            self.assertEqual([p for t, p in launches if t == tool],
                             ["stack32", "stack52", "stack52", "stack32", "stack32", "stack52"])
            changes = results["commands"][tool]["median_stack52_minus_stack32"]
            self.assertEqual(changes, dict.fromkeys(pair.intervals(pair.STACKS), -4))

    def test_order_sign_and_medians(self):
        def row(value):
            return dict.fromkeys(pair.INTERVALS, value)

        runs = [dict(heap=row(10), inline=row(21)), dict(inline=row(15), heap=row(50)),
                dict(heap=row(30), inline=row(36))]
        result = pair.summarize(runs)
        self.assertEqual(result["medians"], dict(heap=row(30), inline=row(21)))
        self.assertEqual(result["median_inline_minus_heap"], row(6))
        self.assertEqual([p["inline_minus_heap"] for p in result["pairs"]], [row(11), row(-35), row(6)])
        for bad in (runs[:2], runs + runs, [runs[0], runs[2], runs[1]]):
            with self.assertRaises(ValueError):
                pair.summarize(bad)

    def test_only_matched_18_fresh_boots_make_a_report(self):
        boots = []

        def boot(args, exercise, *, seed, cpus):
            args.out.mkdir(parents=True)
            kw = exercise.keywords
            tool, policy = kw["case"], kw["command_buffers"]
            self.assertIs(exercise.func, pair.SBASE["first"])
            self.assertEqual((kw["command_image"], kw["command_files"]), (True, "demand"))
            self.assertEqual((args.efi.name, args.cpu_accelerator, cpus), (policy, "kvm", 1))
            self.assertTrue(seed.startswith("seed-source-sbase-cold="))
            self.assertEqual(Path(seed.split("=", 1)[1]).name, tool)
            boots.append((tool, policy))

        def fixture(archives, tool, root, *, first_command):
            self.assertTrue(first_command)
            return tool

        def verified(out, case, profile, policy):
            return {"command": case}, dict.fromkeys(pair.INTERVALS, len(boots))

        report = self.args.out / "buffer-pairs.json"
        with patch.dict(pair.SBASE["DRIVER"], inspect=lambda pkg, embedded: self.assertTrue(embedded)), \
                patch.dict(pair.SBASE, fixture=fixture), patch.object(pair.gui_fixture, "run", boot), \
                patch.object(pair, "verify", verified), patch("subprocess.run") as cpu, patch("builtins.print"):
            pair.compare(self.args)
            self.assertEqual(cpu.call_count, 18)
            cpu.assert_called_with(["bash", pair.HERE / "qemu-ci-cpu.sh", "kvm"], check=True)
            with self.assertRaises(FileExistsError):
                pair.compare(self.args)
            self.assertEqual(len(boots), 18)
            summary = json.loads(report.read_text())
            for tool in ("cat", "wc", "cksum"):
                self.assertEqual([p for cmd, p in boots if cmd == tool],
                                 ["heap", "inline", "inline", "heap", "heap", "inline"])
                for trial in summary["commands"][tool]["pairs"]:
                    self.assertEqual(abs(trial["heap"]["boot"] - trial["inline"]["boot"]), 1)
            self.args.out = self.args.out.parent / "mismatch"
            with patch.object(pair, "verify", side_effect=[({"pages": 6}, {}), ({"pages": 7}, {})]), \
                    self.assertRaises(ValueError):
                pair.compare(self.args)
            self.assertFalse((self.args.out / report.name).exists())

    def test_tcg_and_identical_kernels_rejected_before_launch(self):
        self.args.cpu_accelerator = "tcg"
        with self.assertRaises(ValueError):
            pair.compare(self.args)
        self.args.cpu_accelerator = "kvm"
        self.args.inline_efi.write_bytes(self.args.efi.read_bytes())
        with self.assertRaises(ValueError):
            pair.compare(self.args)
