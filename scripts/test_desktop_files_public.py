"""Offline validation of the one explicitly networked USB observation."""
from io import StringIO
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

import desktop_files_public as live
import gui_fixture
from test_qemu_desktop_usb import BOOT, OPEN

CLOSE = "desktop job wayland exit=0 slices=19 pid=2 ap_ticks=0 ap_calls=0\n"
COUNTS = "usb-tcp: closed pid=2 started=8 connected=7 sent=1034 received=221 denied=0\n"


def totals(line=COUNTS, *, before=BOOT, after=OPEN, close=CLOSE):
    return live.receipt(before, before+after, before+after+line+close, 2)


class PublicNetwork(unittest.TestCase):
    def test_bidirectional_only_if_the_client_read_and_wrote_bytes(self):
        row = totals()
        self.assertEqual(row, dict(started=8, connected=7, sent=1034, received=221, denied=0))
        self.assertTrue(live.observed(row))
        for field in ("connected", "sent", "received"):
            self.assertFalse(live.observed(row | {field: 0}))
        self.assertFalse(live.observed(totals(COUNTS.replace("received=221", "received=0"))))

    def test_reject_mixed_owner_reboots_extra_bytes_and_fabricated_count_shapes(self):
        for line in ("", COUNTS + COUNTS, COUNTS.replace("pid=2", "pid=3"),
                     COUNTS.replace("connected=7", "connected=9"), COUNTS.replace("=221", "=-1"),
                     COUNTS.replace("=1034", "=02"), COUNTS.replace("=221", "=" + str(2**64)),
                     "prefix " + COUNTS, COUNTS.rstrip() + " address=redacted\n",
                     OPEN + COUNTS, BOOT + COUNTS, COUNTS + OPEN, CLOSE + COUNTS):
            with self.subTest(line=line), self.assertRaises(ValueError):
                totals(line)
        for controls in (dict(close=""), dict(close=CLOSE.replace("exit=0", "exit=125")),
                         dict(before=BOOT+COUNTS), dict(after=OPEN+COUNTS),
                         dict(close=CLOSE.replace("pid=2", "pid=3")),
                         dict(after=OPEN.replace("pid=2", "pid=7"))):
            with self.assertRaises(ValueError):
                totals(**controls)
        with self.assertRaises(ValueError):
            live.receipt(BOOT, BOOT + OPEN, BOOT + OPEN + CLOSE + COUNTS, 2)

    def test_no_implicit_egress_with_other_network_or_recording_modes(self):
        for bad in (dict(usb_boot=False), dict(cpu_accelerator="tcg"), dict(usb_tcp=True),
                    dict(telegram_internet=1), dict(record_usb=True), dict(pass_fds=(1,)),
                    dict(network=True), dict(tls_peer_port=9000), dict(seed=Mock()),
                    dict(reboot=Mock()), dict(private_medium=True)):
            options = dict(usb_boot=True, telegram_internet=True) | bad
            args = SimpleNamespace(cpu_accelerator=options.pop("cpu_accelerator", "kvm"), pkg=Mock())
            with self.subTest(mode=bad), self.assertRaises(ValueError):
                gui_fixture.run(args, Mock(), **options)

    def test_network_guest_has_no_inherited_sockets_or_port_forwarding(self):
        with TemporaryDirectory() as tmp, patch.object(gui_fixture.subprocess, "Popen") as spawn, \
                patch.dict(gui_fixture.gui, Qmp=Mock()):
            base = Path(tmp)
            file = base / "firmware"
            file.write_bytes(b"test")
            args = SimpleNamespace(code=file, vars=file, qemu="true", pkg=Mock(),
                                   cpu_accelerator="kvm", verifier=file, out=base / "out")
            gui_fixture.run(args, Mock(), usb_boot=True, telegram_internet=True)
            cmd = spawn.call_args.args[0]
            self.assertNotIn("pass_fds", spawn.call_args.kwargs)
            self.assertEqual(cmd.count("-netdev"), 1)
            self.assertEqual(cmd[cmd.index("-netdev")+1], "user,id=tg,ipv6=off")
            self.assertIn("e1000,netdev=tg", cmd)
            self.assertIn("file=packages.img,format=raw,if=none,id=pkg,readonly=on", cmd)
            self.assertFalse(any("hostfwd" in word or "guestfwd" in word or "video.qmp" in word
                                 for word in cmd))

    def test_manual_only_and_no_private_snapshots_on_failure_or_success(self):
        for allowed, got_data in ((False, False), (True, False), (True, True)):
            with TemporaryDirectory() as tmp:
                base = Path(tmp)
                out = base / "out"
                efi = base / "file.efi"
                efi.write_bytes(b"efi")
                argv = ["live", "--efi", str(efi), "--out", str(out), "--cpu-accelerator", "kvm",
                        "--system", "system", "--program", "Telegram"]
                if allowed:
                    argv.append("--public-telegram")
                paths = []

                def guest(args, callback, **options):
                    self.assertTrue(options["telegram_internet"])
                    self.assertFalse(options["network"])
                    paths.append(args.out)
                    args.out.mkdir()
                    (args.out / "serial.log").write_bytes(b"confidential")
                    (args.out / "failure.ppm").write_bytes(b"confidential")
                    callback.keywords["result"].update(bidirectional=got_data)

                with patch.object(sys, "argv", argv), patch.object(sys, "stderr", StringIO()), \
                        patch.object(sys, "stdout", StringIO()), \
                        patch.dict(live.files.CLIENT, validate=Mock()) as client, \
                        patch.object(gui_fixture, "run", side_effect=guest) as runner:
                    if not allowed:
                        with self.assertRaises(SystemExit):
                            live.main()
                        runner.assert_not_called()
                        client["validate"].assert_not_called()
                        self.assertFalse(out.exists())
                        continue
                    if got_data:
                        live.main()
                    else:
                        with self.assertRaises(RuntimeError):
                            live.main()
                    self.assertEqual(client["validate"].call_count, 2)
                    self.assertEqual([p.name for p in out.iterdir()], ["results.json"])
                    report = json.loads((out / "results.json").read_text())
                    self.assertIs(report["bidirectional"], got_data)
                    self.assertFalse(paths[0].exists())

    def test_manual_workflow_has_one_summary_and_never_uploads_a_guest_directory(self):
        root = Path(__file__).resolve().parents[1]
        flow = (root / ".github/workflows/source-desktop.yml").read_text()
        public = [step for step in flow.split("      - name: ") if "inputs.release_pair == 'files-public'" in step]
        self.assertEqual(len(public), 3)
        build, launch, save = public
        self.assertIn("cargo desktop-usb --features desktop-usb-tcp-proof", build)
        self.assertIn("scripts/desktop_files_public.py --public-telegram --cpu-accelerator kvm", launch)
        self.assertIn("path: target/files-public/results.json", save)
        self.assertNotIn("*", save)
        self.assertNotIn("test-kit", build)


if __name__ == "__main__":
    unittest.main()
