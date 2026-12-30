"""Offline contract tests for the Phone workflow and the public evidence boundary."""
from contextlib import redirect_stderr, redirect_stdout
import io
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from PIL import Image
import yaml

import phone_apk_ci as ci

ROOT = Path(__file__).resolve().parents[1]
VERIFY = os.getenv("PHONE_TEST_VERIFIER")
COUNT = ((2, 2), (12, 16), (18, 27))


def boot(arm, events):
    lines = ["Orbita Phone ARM64 EL1", ci.trace.arm_fixture.READY] if arm else [
        "UEFI entry reached", "android offloaded to AP worker"]
    for pid, (calls, steps) in enumerate(events, 1):
        row = f"code=1600 calls={calls} steps={steps}"
        lines.append("ARM64 APK EL0 " + row if arm else
                     f"native: Android ring3 pid={pid} {row} elapsed_ms=2")
    return "\n".join(lines + ["::warning::private", ""])


class PhoneCi(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.ppm = self.base / "screen.ppm"
        with self.ppm.open("xb") as f:
            f.write(b"P6\n480 1040\n255\n")
            f.truncate(f.tell() + 480 * 1040 * 3)

    def test_dispatch_only_two_architectures_one_verifier_bounded_artifacts(self):
        path = ROOT / ".github/workflows/phone-apk.yml"
        data = yaml.load(path.read_text(), Loader=yaml.BaseLoader)
        self.assertEqual(set(data["on"]), {"workflow_dispatch"})
        inputs = data["on"]["workflow_dispatch"]["inputs"]
        self.assertEqual(inputs["tune"]["type"], "boolean")
        self.assertEqual(inputs["tune"]["default"], "false")
        self.assertIn("test_qemu_apk_tune", path.read_text())
        self.assertIn("test_qemu_apk_palette", path.read_text())
        self.assertIn("test_qemu_apk_window", path.read_text())
        self.assertEqual(inputs["notesize"]["type"], "boolean")
        self.assertEqual(inputs["notesize"]["default"], "false")
        self.assertIn("test_qemu_apk_notesize", path.read_text())
        self.assertEqual(inputs["logbook"]["type"], "boolean")
        self.assertEqual(inputs["logbook"]["default"], "false")
        self.assertEqual(inputs["defaults"]["type"], "boolean")
        self.assertEqual(inputs["defaults"]["default"], "false")
        self.assertEqual(data["permissions"], {"contents": "read"})
        job = data["jobs"]["phone"]
        self.assertEqual(tuple(job["strategy"]["matrix"]["arch"]), ci.TARGETS)
        self.assertEqual(job["strategy"]["fail-fast"], "false")
        steps = job["steps"]
        script = next(step["run"] for step in steps if "test_phone_apk_ci" in step.get("run", ""))
        lines = script.replace("\\\n", " ").splitlines()
        modules = next(line.split() for line in lines if "test_phone_apk_ci" in line)
        self.assertIn("unittest", modules)
        self.assertTrue({"test_qemu_apk_apkpaths", "test_qemu_apk_opentext", "test_qemu_apk_folio",
                         "test_qemu_apk_leaf", "test_qemu_apk_panels",
                         "test_qemu_apk_byline", "test_qemu_apk_voyage", "test_qemu_apk_margin",
                         "test_qemu_apk_timepiece", "test_qemu_apk_epoch"} <= set(modules))
        # A missing continuation is valid bash, but attempts to run the next test as a binary.
        self.assertFalse(any(line.lstrip().startswith("test_qemu_apk_") for line in lines))
        guest = next(step for step in steps if step.get("id") == "guests")
        self.assertEqual(guest["env"]["PHONE_APK_TUNE"], "${{ inputs.tune }}")
        self.assertEqual(guest["env"]["PHONE_APK_NOTESIZE"], "${{ inputs.notesize }}")
        self.assertEqual(guest["env"]["PHONE_APK_LOGBOOK"], "${{ inputs.logbook }}")
        self.assertEqual(guest["env"]["PHONE_APK_DEFAULTS"], "${{ inputs.defaults }}")
        self.assertEqual(steps[0]["with"]["persist-credentials"], "false")
        for step in steps:
            if "uses" in step:
                self.assertRegex(step["uses"], r"@[0-9a-f]{40}$")
            if "run" in step:
                subprocess.run(["bash", "-n"], input=step["run"], check=True, text=True)
        self.assertEqual(path.read_text().count("--example gui_workflow_disk"), 1)
        upload = steps[-1]["with"]
        self.assertEqual(upload["retention-days"], "1")
        self.assertEqual(upload["if-no-files-found"], "error")
        self.assertIn("${{ matrix.arch }}", upload["name"])
        self.assertEqual(upload["path"].splitlines(), [
            "target/phone-proof-${{ matrix.arch }}/*/report.json",
            "target/phone-proof-${{ matrix.arch }}/*/*.png"])
        self.assertLess(ci.PNG_BUDGET + 100_000, 24_000_000)

    def test_default_preferences_are_opt_in_on_both_targets(self):
        for arch in ci.TARGETS:
            with patch.dict(os.environ, {}, clear=True):
                self.assertFalse(ci.arguments([arch]).defaults)
                self.assertTrue(ci.arguments([arch, "--defaults"]).defaults)
            for flag in ("true", "false", "0", "TRUE", "--defaults", ""):
                with patch.dict(os.environ, PHONE_APK_DEFAULTS=flag):
                    self.assertEqual(ci.arguments([arch]).defaults, flag == "true")

    def test_logbook_is_independently_opt_in(self):
        for arch in ci.TARGETS:
            with patch.dict(os.environ, {}, clear=True):
                self.assertFalse(ci.arguments([arch]).logbook)
                self.assertFalse(ci.arguments([arch, "--defaults"]).logbook)
                self.assertTrue(ci.arguments([arch, "--logbook"]).logbook)
                self.assertFalse(ci.arguments([arch, "--logbook"]).defaults)
            for flag in ("true", "false", "0", "TRUE", "--logbook", ""):
                with patch.dict(os.environ, PHONE_APK_LOGBOOK=flag):
                    self.assertEqual(ci.arguments([arch]).logbook, flag == "true")

    def test_notesize_is_independently_opt_in(self):
        for arch in ci.TARGETS:
            with patch.dict(os.environ, {}, clear=True):
                self.assertFalse(ci.arguments([arch]).notesize)
                self.assertFalse(ci.arguments([arch, "--defaults", "--logbook"]).notesize)
                chosen = ci.arguments([arch, "--notesize"])
                self.assertTrue(chosen.notesize)
                self.assertFalse(chosen.defaults or chosen.logbook)
            for flag in ("true", "false", "0", "TRUE", "--notesize", ""):
                with patch.dict(os.environ, PHONE_APK_NOTESIZE=flag):
                    self.assertEqual(ci.arguments([arch]).notesize, flag == "true")
        args, frames, events = ci.scenario("notesize")
        self.assertEqual(args, ["qemu-apk-notesize.py"])
        self.assertEqual(frames, ("opened", "saved", "accepted", "damaged", "repaired"))
        self.assertEqual(events, ((21, 21), (2, 2), (19, 23), (13, 13),
                                  (14, 15), (2, 2), (22, 28), (13, 13),
                                  (21, 21), (2, 2), (19, 23)))

    def test_tune_is_independently_opt_in(self):
        for arch in ci.TARGETS:
            with patch.dict(os.environ, {}, clear=True):
                self.assertFalse(ci.arguments([arch]).tune)
                self.assertFalse(ci.arguments([arch, "--defaults", "--logbook", "--notesize"]).tune)
                chosen = ci.arguments([arch, "--tune"])
                self.assertTrue(chosen.tune)
                self.assertFalse(chosen.defaults or chosen.logbook or chosen.notesize)
            for flag in ("true", "false", "0", "TRUE", "--tune", ""):
                with patch.dict(os.environ, PHONE_APK_TUNE=flag):
                    self.assertEqual(ci.arguments([arch]).tune, flag == "true")
        args, frames, events = ci.scenario("tune")
        self.assertEqual(args, ["qemu-apk-tune.py"])
        self.assertEqual(frames, ("opened", "nested", "unchanged", "stopped", "reopened", "changed"))
        self.assertEqual(events, ((2, 2), (17, 21), (38, 46), (13, 13), (15, 15),
                                  (2, 2), (17, 22), (26, 29)))

    def test_stacked_buttons_and_persisted_themes_have_independent_native_traces(self):
        frame = ci.scenario("frame")
        shade = ci.scenario("shade")
        self.assertEqual(frame, (["qemu-apk-window.py", "--app", "frame"],
                                ("opened", "hidden", "shown", "hidden-again", "shown-again"),
                                ((2, 2), (11, 14), (6, 7), (9, 12), (6, 7), (9, 12))))
        self.assertEqual(shade, (["qemu-apk-window.py", "--app", "shade"],
                                ("opened", "save-day", "reopened", "save-night", "restored"),
                                ((2, 2), (43, 52), (13, 15), (2, 2), (43, 54),
                                 (13, 14), (2, 2), (43, 52))))
        for name, target in [("frame", "shade"), ("shade", "frame")]:
            with patch.dict(ci.WINDOWS["DIGESTS"], {name: ci.WINDOWS["DIGESTS"][target]}):
                with self.assertRaises(ValueError):
                    ci.scenario(name)

    def test_each_fragment_reopens_from_its_own_signed_package(self):
        for name, other, cost in [
            ("fragment", "args", (31, 37)), ("args", "fragment", (43, 49)),
            ("choice", "fields", (35, 42)), ("caption", "choice", (44, 51)),
            ("fields", "caption", (37, 43)),
        ]:
            click = (13, 13) if name == "caption" else (4, 4)
            self.assertEqual(ci.scenario(name), (["qemu-apk-fragment.py", "--app", name],
                             ("opened", "pressed", "reopened", "pressed-again"),
                             ((2, 2), cost, click) * 2))
            with patch.dict(ci.FRAGMENTS["DIGESTS"], {name: ci.FRAGMENTS["DIGESTS"][other]}):
                with self.assertRaises(ValueError):
                    ci.scenario(name)
        with self.assertRaises(ValueError):
            ci.FRAGMENTS["inputs"]("other")

    def test_toolbar_needs_all_native_actions_and_back_is_a_shell_event(self):
        argv, frames, calls = ci.scenario("toolbar")
        self.assertEqual(argv, ["qemu-apk-toolbar.py"])
        self.assertEqual((len(frames), len(set(frames))), (15, 15))
        self.assertEqual(frames[1:4], ("initial-menu", "back-to-page", "open-again"))
        self.assertEqual(calls, ((2, 2), (33, 43), (8, 11), (8, 14), (6, 14),
                                 (4, 4), (8, 11), (2, 2), (33, 43)))

    def test_two_dex_files_recreate_application_fields_on_reopen(self):
        argv, frames, calls = ci.scenario("bootslots")
        self.assertEqual(argv, ["qemu-apk-bootslots.py"])
        self.assertEqual(frames, ("opened", "cleared", "recovered", "cleared-again", "reopened"))
        start = ((14, 17), (2, 2), (17, 21))
        self.assertEqual(calls, (*start, (13, 16), (17, 20), (13, 16), *start))

    def test_original_apk_header_survives_only_until_private_file_is_deleted(self):
        argv, frames, calls = ci.scenario("apkpaths")
        self.assertEqual(argv, ["qemu-apk-apkpaths.py"])
        self.assertEqual(frames, ("opened", "saved", "reopened", "cleared", "rechecked"))
        start = ((51, 53), (2, 2))
        self.assertEqual(calls, (*start, (54, 70), (76, 118), *start, (69, 108),
                                 (50, 65), *start, (54, 70)))

    def test_tapping_cancel_and_grant_are_separate_from_dispatch(self):
        argv, frames, calls = ci.scenario("opentext")
        self.assertEqual(argv, ["qemu-apk-opentext.py"])
        self.assertEqual(frames, ("opened", "cancelled-picker", "cancelled-confirm", "cancelled",
                                  "document-picker", "document-confirm", "document"))
        self.assertEqual(calls, ((2, 2), (10, 12), (9, 10), (4, 8), (9, 10), (29, 45)))

    def test_a_fragment_menu_owns_the_file_choice_and_response(self):
        argv, frames, calls = ci.scenario("folio")
        self.assertEqual(argv, ["qemu-apk-folio.py"])
        self.assertEqual(frames, ("opened", "cancelled-menu", "cancelled-picker", "cancelled-confirm",
                                  "cancelled", "document-menu", "document-picker", "document-confirm",
                                  "document", "cleared"))
        self.assertEqual(calls, ((2, 2), (28, 36), (11, 14), (4, 8), (11, 14), (31, 47), (4, 4)))

    def test_leaf_uses_a_single_document_picker_and_panels_reopens_saved_choices(self):
        argv, frames, calls = ci.scenario("leaf")
        self.assertEqual(argv, ["qemu-apk-leaf.py"])
        self.assertEqual(frames, ("opened", "cancelled-picker", "cancelled-confirm", "cancelled",
                                  "document-picker", "document-confirm", "document"))
        self.assertEqual(calls, ((2, 2), (26, 32), (11, 12), (4, 8), (11, 12), (31, 47)))
        argv, frames, calls = ci.scenario("panels")
        self.assertEqual(argv, ["qemu-apk-panels.py"])
        self.assertEqual(frames, ("opened", "wrapped", "choices", "large", "reopened",
                                  "unwrapped", "after-change"))
        self.assertEqual(calls, ((2, 2), (31, 38)) * 3)

    def test_byline_and_voyage_wait_for_the_users_decision(self):
        argv, frames, calls = ci.scenario("byline")
        self.assertEqual(argv, ["qemu-apk-byline.py"])
        self.assertEqual(frames, ("opened", "cancelled-picker", "cancelled-confirm", "cancelled",
                                  "document-picker", "document-confirm", "document"))
        self.assertEqual(calls, ((2, 2), (30, 37), (11, 12), (7, 11), (11, 12), (46, 73)))
        argv, frames, calls = ci.scenario("voyage")
        self.assertEqual(argv, ["qemu-apk-voyage.py"])
        self.assertEqual(frames, ("opened", "review-link", "cancelled", "confirm-link", "browser",
                                  "address", "editor", "pasted", "saved"))
        self.assertEqual(calls, ((2, 2), (24, 29), (10, 11), (10, 11)))

    def test_margin_reopens_the_preference_twice_and_applies_it(self):
        argv, frames, calls = ci.scenario("margin")
        self.assertEqual(argv, ["qemu-apk-margin.py"])
        self.assertEqual(frames, ("opened", "wrapped", "reopened", "unwrapped", "after-change"))
        self.assertEqual(calls, ((2, 2), (41, 50)) * 3)

    def test_timepiece_checks_both_clock_samples(self):
        argv, frames, calls = ci.scenario("timepiece")
        self.assertEqual(argv, ["qemu-apk-timepiece.py"])
        self.assertEqual(frames, ("opened", "sampled", "again"))
        self.assertEqual(calls, ((2, 2), (12, 14), (16, 30), (16, 30)))

    def test_epoch_provider_is_initialized_on_both_opens(self):
        argv, frames, calls = ci.scenario("epoch")
        self.assertEqual(argv, ["qemu-apk-epoch.py"])
        self.assertEqual(frames, ("opened", "reopened"))
        self.assertEqual(calls, ((33, 44), (2, 2), (7, 9)) * 2)

    def test_origin_checks_authority_before_both_launches(self):
        argv, frames, calls = ci.scenario("origin")
        self.assertEqual(argv, ["qemu-apk-origin.py"])
        self.assertEqual(frames, ("opened", "reopened"))
        self.assertEqual(calls, ((42, 55), (2, 2), (7, 9)) * 2)

    def test_all_real_command_lines_stop_at_qemu_with_no_nic(self):
        class StopBeforeBoot(Exception):
            pass

        self.assertEqual(ci.CASES, ("members", "pocket", "selfapk", "classpath", "typenames",
                                    "sessionowner", "palette", "frame", "shade", "fragment", "args",
                                    "choice", "caption", "fields", "toolbar", "bootslots", "apkpaths", "opentext", "folio", "leaf", "panels", "byline", "voyage", "margin", "timepiece", "epoch", "origin"))
        for arch in ci.TARGETS:
            for name in ci.CASES + ("defaults", "logbook", "notesize", "tune"):
                with self.subTest(arch=arch, name=name):
                    argv = ci.command(arch, ci.scenario(name)[0], self.base / (arch + name))
                    self.assertNotIn("--download", argv)
                    self.assertEqual(argv[argv.index("--verifier") + 1], "target/release/examples/gui_workflow_disk")
                    if name in ci.COUNTERS:
                        self.assertIn("--offline", argv)
                    # Exercising the actual scripts catches a silent fallback to
                    # the network installer, default QEMU NIC or x86 TCG.
                    argv += ["--qemu", sys.executable]
                    for flag in ("--verifier", "--efi", "--pkg", "--code", "--vars", "--image"):
                        argv.extend([flag, self.ppm])
                    with patch.object(sys, "argv", list(map(str, argv[2:]))), \
                            patch("http.server.ThreadingHTTPServer", side_effect=AssertionError), \
                            patch.object(subprocess, "run") as seed, \
                            patch.object(subprocess, "Popen", side_effect=StopBeforeBoot) as start, \
                            self.assertRaises(StopBeforeBoot):
                        runpy.run_path(str(argv[2]), run_name="__main__")
                    seed.assert_called_once()
                    self.assertEqual(seed.call_args.args[0][1], "seed-android-" + name)
                    cmd = start.call_args.args[0]
                    self.assertEqual(cmd[cmd.index("-nic") + 1], "none")
                    self.assertNotIn("-netdev", cmd)
                    if arch == "arm64":
                        self.assertEqual(cmd[cmd.index("-m") + 1], "768")
                        self.assertTrue(cmd[cmd.index("-machine") + 1].startswith("virt,"))
                        self.assertIn("-kernel", cmd)
                    else:
                        self.assertEqual(cmd[cmd.index("-accel") + 1], "kvm")
                        self.assertIn("q35", cmd)
        with patch.object(sys, "argv", ["devices", "--out", "temp", "--offline", "--route"]), \
                redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            ci.DEVICES["arguments"]()

    def test_x86_runner_rechecks_kvm_before_each_boot_and_preserves_qmp(self):
        path = ROOT / ".github/workflows/phone-apk.yml"
        job = yaml.load(path.read_text(), Loader=yaml.BaseLoader)["jobs"]["phone"]
        shell = next(s["run"] for s in job["steps"] if s.get("id") == "guests")
        (self.base / "scripts").mkdir()
        check = self.base / "scripts/qemu-ci-cpu.sh"
        check.write_text('echo "$1" >> checks\necho kvm\n')
        fake = self.base / "qemu"
        fake.write_text('#!/bin/sh\nprintf "%s\\n" "$@"\n')
        fake.chmod(0o700)
        # Substitute both executables. Do not require or access a real KVM device.
        shell = shell.replace("/usr/bin/qemu-system-x86_64", '"$GITHUB_WORKSPACE/qemu"')
        shell = shell.replace('/usr/bin/python3 -B scripts/phone_apk_ci.py "$ARCH"',
                              'for i in 1 2; do "$QEMU_BIN" -qmp stdio "two words"; done')
        env = dict(os.environ, ARCH="x86_64", GITHUB_WORKSPACE=str(self.base),
                   RUNNER_TEMP=str(self.base))
        def execute():
            return subprocess.run(["bash", "-euc", shell], cwd=self.base, env=env,
                                  text=True, capture_output=True)
        result = execute()
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stdout.splitlines(), ["-qmp", "stdio", "two words"] * 2)
        self.assertEqual((self.base / "checks").read_text().splitlines(), ["kvm"] * 2)
        check.write_text("exit 42\n")
        result = execute()
        self.assertEqual((result.returncode, result.stdout), (42, ""))

    def test_matrix_exports_only_numeric_reports_and_named_rgb_frames(self):
        for arch in ci.TARGETS:
            selected = ci.CASES + ("defaults", "logbook", "notesize", "tune")
            self.assertEqual((len(ci.CASES), len(set(selected))), (27, 31))
            todo = iter(selected)
            out = self.base / arch

            def fixture(argv):
                name = next(todo)
                _, frames, sequence = ci.scenario(name)
                folder = argv[-1]
                folder.mkdir()
                arm = arch == "arm64"
                logs = (["serial", "reboot"] if name in ci.COUNTERS else ["serial"])
                if arm:
                    logs = ([name + "-install", name + "-reopen"] if name in ci.COUNTERS
                            else ["android_" + name])
                for log in logs:
                    (folder / (log + ".log")).write_text(boot(arm, sequence or COUNT))
                (folder / "result.json").write_text("private")
                (folder / "other.png").write_bytes(b"private")
                for frame in frames:
                    (folder / (frame + ".ppm")).hardlink_to(self.ppm)
                return 0

            with patch.object(ci, "invoke", fixture), redirect_stdout(io.StringIO()) as output:
                self.assertEqual(ci.run(arch, out, defaults=True, logbook=True, notesize=True, tune=True), 0)
            self.assertNotIn("private", output.getvalue())
            self.assertEqual({p.name for p in out.iterdir()}, set(selected))
            for name in selected:
                _, frames, sequence = ci.scenario(name)
                case = out / name
                expected = {"report.json", *(frame + ".png" for frame in frames)}
                self.assertEqual({p.name for p in case.iterdir()}, expected)
                report = json.loads((case / "report.json").read_text())
                self.assertEqual(set(report), {"ok", "phase", "exit", "frames", "boots",
                                               "code_bytes", "events", "calls", "steps"})
                self.assertTrue(all(type(n) is int for n in report.values()))
                self.assertEqual((report["ok"], report["frames"]), (1, len(frames)))
                self.assertEqual(report["events"], len(sequence or COUNT * 2))
                with Image.open(case / (frames[0] + ".png")) as img:
                    self.assertEqual((img.format, img.size, img.mode), ("PNG", (480, 1040), "RGB"))
                    img.verify()
            self.assertLess(sum(p.stat().st_size for p in out.glob("*/*")), 24_000_000)
            with self.assertRaises(FileExistsError):
                ci.run(arch, out)

    def test_timepiece_cannot_reset_the_shared_png_budget(self):
        cases = ("margin", "timepiece")
        queue = iter(cases)
        out = self.base / "limited"

        def fixture(argv):
            _, frames, sequence = ci.scenario(next(queue))
            raw = argv[-1]
            raw.mkdir()
            (raw / "serial.log").write_text(boot(False, sequence))
            for frame in frames:
                (raw / (frame + ".ppm")).hardlink_to(self.ppm)
            return 0

        # Margin consumes its full allowance. Only one more frame fits.
        size = len(ci.png(self.ppm, ci.PNG_BUDGET))
        budget = (len(ci.scenario("margin")[1]) + 1) * size
        with patch.object(ci, "invoke", fixture), patch.object(ci, "CASES", cases), \
                patch.object(ci, "PNG_BUDGET", budget), redirect_stdout(io.StringIO()):
            self.assertEqual(ci.run("x86_64", out), 1)
        self.assertEqual(sum(p.stat().st_size for p in out.glob("*/*.png")), budget)
        self.assertEqual(json.loads((out / "margin/report.json").read_text())["ok"], 1)
        report = json.loads((out / "timepiece/report.json").read_text())
        self.assertEqual((report["ok"], report["phase"], report["frames"]), (0, 4, 1))
        self.assertEqual({p.name for p in (out / "timepiece").iterdir()}, {"report.json", "opened.png"})

    def test_clock_samples_stay_private_even_as_numeric_metadata(self):
        counters = dict(boots=1, code_bytes=1600, events=4, calls=46, steps=76)
        invalid = [
            {**counters, "utc_ms": 1783023006999},
            {**counters, "events": "private"},
            {**counters, "steps": True},
            {**counters, "calls": -1},
            {**counters, "steps": 2**64},
            {k: v for k, v in counters.items() if k != "boots"},
        ]
        for attempt, extra in enumerate(invalid):
            out = self.base / str(attempt)
            with patch.object(ci, "CASES", ("timepiece",)), patch.object(ci, "invoke", return_value=0), \
                    patch.object(ci, "inspect", return_value=extra), redirect_stdout(io.StringIO()) as log:
                self.assertEqual(ci.run("arm64", out), 1)
            report = out / "timepiece" / "report.json"
            self.assertEqual(list(report.parent.iterdir()), [report])
            self.assertEqual(json.loads(report.read_text()), {"ok": 0, "phase": 3, "exit": 0, "frames": 0})
            self.assertNotIn("private", log.getvalue())
            self.assertNotIn("1783023006999", log.getvalue())

    def test_no_mixed_or_missing_boot_and_no_network(self):
        for arch in ci.TARGETS:
            arm = arch == "arm64"
            first, second = (("pocket-install.log", "pocket-reopen.log") if arm else ("serial.log", "reboot.log"))
            (self.base / first).write_text(boot(arm, COUNT))
            with self.assertRaises(ValueError):
                ci.inspect(self.base, arch, "pocket", None)
            text = boot(arm, COUNT)
            for wrong in (text + "DHCP bound", text + boot(not arm, COUNT), text.replace("1600", "1720"),
                          boot(arm, COUNT[1:]), boot(not arm, COUNT)):
                (self.base / second).write_text(wrong)
                with self.assertRaises((ValueError, RuntimeError)), redirect_stdout(io.StringIO()):
                    ci.inspect(self.base, arch, "pocket", None)

    def test_reject_oversize_malformed_or_redirected_frames(self):
        alias = self.base / "alias.ppm"
        alias.symlink_to(self.ppm)
        with self.assertRaises(ValueError):
            ci.png(alias, ci.PNG_BUDGET)
        with self.assertRaises(ValueError):
            ci.png(self.ppm, 1)
        for data in (b"P6\n1 1\n255\nabc", b"P6\n480 1040\n255\n", bytes(1_500_001)):
            self.ppm.write_bytes(data)
            with self.assertRaises(ValueError):
                ci.png(self.ppm, ci.PNG_BUDGET)

    def test_failed_guests_do_not_hide_other_cases_or_export_private_logs(self):
        exits = [124 if item == "members" else 0 if item == "classpath" else 1 for item in ci.CASES]
        with patch.object(ci, "invoke", side_effect=exits) as run, \
                redirect_stdout(io.StringIO()):
            self.assertEqual(ci.run("x86_64", self.base / "errors"), 1)
        self.assertEqual(run.call_count, len(ci.CASES))
        for name in ci.CASES:
            case = self.base / "errors" / name
            self.assertEqual(list(case.iterdir()), [case / "report.json"])
            report = json.loads((case / "report.json").read_text())
            self.assertEqual(report["ok"], 0)
            self.assertEqual(report["phase"], 3 if name == "classpath" else 2)

    @unittest.skipUnless(VERIFY, "set PHONE_TEST_VERIFIER to the built gui_workflow_disk")
    def test_each_seed_populates_only_the_source_on_a_new_volume(self):
        for name in ci.CASES + ("defaults", "logbook", "notesize", "tune"):
            if name in ci.COUNTERS:
                apk = ROOT / "crates/orbita-apk/tests" / name / ci.COUNTERS[name][1]
                saved = "/home/user/Android/dev.orbita." + name + ".apk"
            elif name in ci.WINDOWS["DIGESTS"] or name in ci.FRAGMENTS["DIGESTS"]:
                family = ci.WINDOWS if name in ci.WINDOWS["DIGESTS"] else ci.FRAGMENTS
                apk, source, saved = family["inputs"](name)
                self.assertEqual(source, f"/home/user/Загрузки/{name.capitalize()}.apk")
                self.assertEqual(saved, f"/home/user/Android/dev.orbita.{name}.apk")
            else:
                app = runpy.run_path(str(ci.HERE / f"qemu-apk-{name}.py"))
                apk, saved = app["APK"], app["SAVED"]
            with tempfile.TemporaryDirectory(dir=self.base) as tmp:
                disk = Path(tmp) / "disk.img"
                seed = [VERIFY, "seed-android-" + name, disk]
                subprocess.run(seed, check=True, timeout=15)
                source = "/home/user/Загрузки/" + apk.name
                self.assertEqual(subprocess.check_output([VERIFY, "read", disk, source]), apk.read_bytes())
                self.assertEqual(subprocess.run([VERIFY, "read", disk, saved]).returncode, 3)


if __name__ == "__main__":
    unittest.main()
