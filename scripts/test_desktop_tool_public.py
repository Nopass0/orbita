"""Offline verification of the consent, output and lifecycle gates."""
from contextlib import redirect_stderr
from io import StringIO
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

import desktop_tool_public as tool
from test_desktop_files_public import CLOSE, COUNTS
from test_qemu_desktop_usb import BOOT, OPEN


class ToolInternet(unittest.TestCase):
    def test_cancel_lifecycle_keeps_the_owner_and_excludes_log_lines(self):
        log = BOOT + OPEN + "private.example\n" + COUNTS + CLOSE.replace("exit=0", "exit=2")
        report = tool.receipt(BOOT, log)
        self.assertTrue(report["bidirectional"])
        self.assertEqual(report["job"]["exit"], 2)
        self.assertNotIn("private", json.dumps(report))
        for change in ("", COUNTS.replace("received=221", "received=0")):
            row = tool.receipt(BOOT, log.replace(COUNTS, change))
            self.assertFalse(row["bidirectional"])
            self.assertEqual(row["tcp"] is None, change == "")

    def test_successful_wait_and_failed_next_exec_remain_independent(self):
        wait = ("usb-wait: pid=2 error=0 children=0 protocol=0 exit_call=231 reaped=1 "
                "api=1 copied=1 exec=1 status=0 next=1/1/13/13/4/2/2/0/0/0/0\n")
        log = BOOT + OPEN + "private.example\n" + wait + COUNTS + CLOSE.replace("exit=0", "exit=126")
        report = tool.receipt(BOOT, log)
        self.assertEqual(report["job"]["exit"], 126)
        self.assertEqual(report["job"]["wait"]["child_exit"], 0)
        self.assertEqual(report["job"]["wait"]["next"]["first_target"], "private_blocks")
        self.assertEqual(report["job"]["wait"]["next"]["first_errno"], 13)
        self.assertNotIn("private.example", json.dumps(report))
        with self.assertRaises(ValueError):
            tool.receipt(BOOT, log.replace("next=1", "next=private"))

    def test_no_mixed_session_replayed_or_unbounded_counters(self):
        for rows in (COUNTS + OPEN + CLOSE, OPEN + CLOSE + COUNTS, OPEN + BOOT + COUNTS + CLOSE,
                     OPEN + COUNTS + COUNTS + CLOSE, OPEN + COUNTS, OPEN + COUNTS.replace("pid=2", "pid=3") + CLOSE,
                     OPEN + COUNTS.replace("=221", "=" + str(2**64)) + CLOSE,
                     OPEN + COUNTS.rstrip() + " name=priv\n" + CLOSE,
                     OPEN + COUNTS + CLOSE.replace("pid=2", "pid=3")):
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                tool.receipt(BOOT, BOOT + rows)
        with self.assertRaises(ValueError):
            tool.receipt(BOOT + COUNTS, BOOT + COUNTS + OPEN + CLOSE)

    def test_egress_is_exclusive_and_never_recorded(self):
        for flags in (dict(usb_boot=False), dict(cpu="tcg"), dict(usb_tcp=True), dict(tool_internet=1),
                      dict(record_usb=True), dict(telegram_internet=True), dict(usb_read_proof=True),
                      dict(pass_fds=(1,)), dict(network=True), dict(tls_peer_port=9000), dict(seed=Mock()),
                      dict(reboot=Mock()), dict(private_medium=True)):
            options = dict(usb_boot=True, tool_internet=True) | flags
            args = SimpleNamespace(cpu_accelerator=options.pop("cpu", "kvm"), pkg=Mock())
            with self.subTest(mode=flags), self.assertRaises(ValueError):
                tool.gui_fixture.run(args, Mock(), **options)

    def test_refuses_without_confirmation_and_kvm(self):
        base = ["desktop_tool_public.py", "--out", "unused", "--updater-root", "unused"]
        with patch.object(tool.gui_fixture, "run") as run:
            for mode in (["--cpu-accelerator", "kvm"], ["--cpu-accelerator", "tcg", "--confirm-tool-network"]):
                with patch.object(sys, "argv", base + mode), redirect_stderr(StringIO()), self.assertRaises(SystemExit):
                    tool.main()
            run.assert_not_called()

    def test_only_fixed_fields_leave_the_guest_after_approval(self):
        with TemporaryDirectory() as path:
            dest = Path(path) / "proof"
            args = ["desktop_tool_public.py", "--updater-root", path, "--out", str(dest),
                    "--cpu-accelerator", "kvm", "--confirm-tool-network"]

            def run(opts, exercise, **flags):
                self.assertTrue(flags["usb_boot"] and flags["tool_internet"])
                self.assertFalse(flags["network"])
                self.assertNotEqual(opts.out, dest)
                opts.out.mkdir()
                for name in ("serial.log", "failure.ppm", "release-private.ppm", "release-retry.ppm"):
                    (opts.out / name).write_text("private")
                exercise.keywords["result"].update(bidirectional=False, failure=False)

            with patch.object(sys, "argv", args), patch.object(tool.gui_fixture, "run", run), self.assertRaises(RuntimeError):
                tool.main()
            self.assertEqual(list(dest.iterdir()), [dest / "results.json"])
            self.assertNotIn("private", (dest / "results.json").read_text())
            self.assertEqual(tool.FRAMES, ("release-selected.ppm", "release-consent.ppm"))

    def test_rejects_a_changed_configuration_before_boot(self):
        def build(*args, **kwargs):
            length, _ = tool.CONFIG
            return {"files": {"/programs/discord.files/launcher.conf": {"bytes": length, "sha256": "0"*64}}}

        with patch.object(tool.release, "resources_for"), patch.object(tool.release, "tools_for"), \
                patch.dict(tool.files.BUILD, build=build), patch.dict(tool.OFFLINE, verify_inputs=Mock()), \
                self.assertRaisesRegex(ValueError, "configuration"):
            tool.media(None, efi=None, program=None, pins={})
