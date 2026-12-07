"""Tests of host orchestration and transcript validation, not guest networking."""

import hashlib
import json
import os
import runpy
import socket
import struct
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

SMOKE = runpy.run_path(str(Path(__file__).with_name("qemu-orbita-net-smoke.py")))
TOKEN = "00112233445566778899aabbccddeeff"


def transcript(role):
    index = 0 if role == "server" else 1
    stage = SMOKE["HEADLESS"] if role == "server" else SMOKE["GUI"]
    return [SMOKE["BOOT"], stage, *SMOKE["markers"](role, TOKEN), SMOKE["STATUSES"][index]]


def check(role, lines):
    return SMOKE["transcript_ready"]("\n".join([*lines, ""]), role, TOKEN)


class TranscriptTest(unittest.TestCase):
    def test_complete_profiles(self):
        self.assertTrue(check("server", transcript("server")))
        self.assertTrue(check("client", transcript("client")))

    def test_incomplete_logs_do_not_pass(self):
        self.assertFalse(check("server", transcript("server")[:-1]))
        self.assertFalse(check("client", transcript("client")[:1]))
        self.assertFalse(SMOKE["transcript_ready"]("\n".join(transcript("client")),
                                                  "client", TOKEN))

    def test_same_or_wrong_role_evidence_rejects(self):
        with self.assertRaisesRegex(ValueError, "invalid application event"):
            check("server", transcript("client"))

    def test_wrong_token_or_address_rejects(self):
        for old, new in ((TOKEN, "f" * len(TOKEN)), ("10.77.0.1", "127.0.0.1")):
            lines = [line.replace(old, new) for line in transcript("client")]
            with self.subTest(old=old), self.assertRaisesRegex(ValueError, "peer, or challenge"):
                check("client", lines)

    def test_wrong_order_and_premature_exit_reject(self):
        lines = transcript("client")
        lines[1], lines[2] = lines[2], lines[1]
        with self.assertRaisesRegex(ValueError, "follow boot/profile"):
            check("client", lines)
        with self.assertRaisesRegex(ValueError, "exited before"):
            check("server", [*transcript("server")[:3], transcript("server")[-1]])

    def test_reboot_panic_wrong_profile_and_failed_exit_reject(self):
        for line, reason in ((SMOKE["BOOT"], "rebooted"), ("PANIC: broken", "guest fault"),
                             (SMOKE["GUI"], "unexpected GUI")):
            with self.subTest(line=line), self.assertRaisesRegex(ValueError, reason):
                check("server", [*transcript("server"), line])
        with self.assertRaisesRegex(ValueError, "failed ring3 exit"):
            check("client", [line.replace("exit=0", "exit=1") for line in transcript("client")])

    def test_no_gop_fails_with_role_specific_diagnostic(self):
        for role, reason in (("server", "no-GOP-capable headless build"),
                             ("client", "graphics output unavailable")):
            lines = [SMOKE["BOOT"], SMOKE["NO_GOP"]]
            with self.subTest(role=role), self.assertRaisesRegex(ValueError, reason):
                check(role, lines)
            # A partially flushed diagnostic cannot be mistaken for a full line.
            self.assertFalse(SMOKE["transcript_ready"]("\n".join(lines), role, TOKEN))

    def test_oversize_and_duplicate_event_reject(self):
        with self.assertRaisesRegex(ValueError, "exceeds limit"):
            SMOKE["transcript_ready"](" " * (SMOKE["MAX_SERIAL_BYTES"] + 1), "server", TOKEN)
        with self.assertRaisesRegex(ValueError, "invalid application event"):
            lines = transcript("client")
            check("client", [*lines[:3], lines[2], *lines[3:]])


class BootOnlyTest(unittest.TestCase):
    def test_both_desktop_boots_require_their_own_mac_in_order(self):
        for role, mac in (("server", SMOKE["SERVER_MAC"]), ("client", SMOKE["CLIENT_MAC"])):
            nic = f"Orbita OS: e1000 up at 00:07.0 mac={mac} link=true"
            lines = [SMOKE["BOOT"], nic, SMOKE["GUI"], ""]
            checker = SMOKE["boot_only_ready"]
            self.assertTrue(checker("\r\n".join(lines), role))
            self.assertFalse(checker("\n".join(lines[:-1]), role))
            with self.assertRaisesRegex(ValueError, "unexpected e1000 MAC"):
                checker("\n".join(lines), "client" if role == "server" else "server")
            with self.assertRaisesRegex(ValueError, "out of order"):
                checker("\n".join([lines[0], lines[2], lines[1], ""]), role)
            self.assertFalse(checker("\n".join([lines[0], lines[2], ""]), role))
            with self.assertRaisesRegex(ValueError, "e1000 link is down"):
                checker("\n".join([lines[0], nic.replace("true", "false"), lines[2], ""]), role)

    def test_boot_only_vga_does_not_change_real_tcp_profile(self):
        command = SMOKE["qemu_command"]
        args = ("qemu", "code", "vars", "disk", "serial", "server", 5)
        legacy = command(*args)
        boot = command(*args, boot_only=True)
        self.assertEqual(legacy[legacy.index("-vga")+1], "none")
        self.assertEqual(boot[boot.index("-vga")+1], "std")
        self.assertEqual(legacy[legacy.index("-netdev")+1], boot[boot.index("-netdev")+1])


class LinkCaptureTest(unittest.TestCase):
    @staticmethod
    def dhcp(mac):
        source = bytes.fromhex(mac.replace(":", ""))
        payload = bytearray(244)
        payload[:3] = b"\x01\x01\x06"
        payload[28:34] = source
        payload[236:] = bytes.fromhex("63825363350101ff")
        ip = b"\x45" + b"\x00" * 8 + b"\x11" + b"\x00" * 10
        udp = struct.pack("!HHHH", 68, 67, 8 + len(payload), 0)
        return b"\xff" * 6 + source + b"\x08\x00" + ip + udp + payload

    @staticmethod
    def pcap(*frames, order="<"):
        ret = struct.pack(order + "IHHIIII", 0xa1b2c3d4, 2, 4, 0, 0, 1600, 1)
        for f in frames:
            ret += struct.pack(order + "IIII", 0, 0, len(f), len(f)) + f
        return ret

    def test_same_two_frame_hashes_required_at_both_filters(self):
        s, c = [self.dhcp(SMOKE[role]) for role in ("SERVER_MAC", "CLIENT_MAC")]
        with tempfile.TemporaryDirectory() as directory:
            a, b = (Path(directory) / name for name in ("first.pcap", "second.pcap"))
            a.write_bytes(self.pcap(s, c))
            endpoints = dict(server=a, client=b)
            self.assertIsNone(SMOKE["link_evidence"](endpoints))
            b.write_bytes(self.pcap(s))
            self.assertIsNone(SMOKE["link_evidence"](endpoints))
            b.write_bytes(self.pcap(c, s, order=">"))
            self.assertEqual(SMOKE["link_evidence"](endpoints), {
                SMOKE["SERVER_MAC"]: hashlib.sha256(s).hexdigest(),
                SMOKE["CLIENT_MAC"]: hashlib.sha256(c).hexdigest(),
            })

    def test_complete_fingerprints_ignore_partial_record_and_non_discover(self):
        s = self.dhcp(SMOKE["SERVER_MAC"])
        non_discover = s[:-2] + b"\x03\xff"
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "link.pcap"
            path.write_bytes(self.pcap(non_discover, s)[:-3])
            self.assertEqual(SMOKE["capture_dhcps"](path), {})
            path.write_bytes(bytes(SMOKE["MAX_CAPTURE_BYTES"] + 1))
            with self.assertRaisesRegex(ValueError, "evidence budget"):
                SMOKE["capture_dhcps"](path)

    def test_filter_is_opt_in_and_on_the_private_socket_netdev(self):
        command = SMOKE["qemu_command"]
        args = ("qemu", "code", "vars", "disk", "serial", "server", 5)
        self.assertNotIn("-object", command(*args, boot_only=True))
        selected = command(*args, boot_only=True, capture="link,server.pcap")
        self.assertIn("filter-dump,id=linktrace,netdev=link,file=link,,server.pcap,maxlen=1600", selected)
        self.assertIn("socket,id=link,fd=5", selected)
        self.assertNotIn("user", selected)


class BootEvidenceTest(unittest.TestCase):
    def exercise(self, verify, change, *, late_fault=False, launch_failure=False, tcp=False):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            report = "tcp-evidence.json" if tcp else "boot-evidence.json"
            args = SimpleNamespace(boot_only=not tcp, challenge=TOKEN, server_disk=root / "server.img",
                client_disk=root / "client.img", ovmf_code=root / "code.fd",
                ovmf_vars=root / "vars.fd", qemu="qemu", qemu_data=None, timeout=2,
                out=root / "out", verify_small_inputs=verify)
            for f in (args.server_disk, args.client_disk, args.ovmf_code, args.ovmf_vars):
                f.write_bytes(b"test image")
            events = []
            tmp_by_role = {}
            class Guest:
                def __init__(self, role):
                    self.role = role
                def poll(self):
                    return None
                def terminate(self):
                    events.append(("terminated", self.role))
                def wait(self, timeout=None):
                    # Simulate a changed source manifest at the cleanup boundary.
                    if change and self.role == "client":
                        args.client_disk.write_bytes(b"changed")
                    if late_fault and self.role == "client":
                        with (args.out / "client.serial").open("a") as log:
                            log.write("PANIC: late guest fault after first frame\n")
                    self_tmp = tmp_by_role[self.role]
                    assert (self_tmp / "overlay").is_file()
                    events.append(("waited", self.role))
                    assert not (args.out / report).exists()

            def launch(command, **kwargs):
                serial = Path(command[command.index("-serial") + 1].removeprefix("file:"))
                role = serial.stem
                env = kwargs["env"]
                tmp = Path(env["TMPDIR"])
                self.assertEqual(env["TEMP"], str(tmp))
                self.assertEqual(env["TMP"], str(tmp))
                self.assertEqual(tmp.parent.parent, args.out.resolve())
                self.assertEqual(tmp.name, role)
                self.assertTrue(tmp.is_dir())
                tmp_by_role[role] = tmp
                (tmp / "overlay").write_bytes(b"disposable")
                if launch_failure and role == "client":
                    raise OSError("could not start the second guest")
                mac = SMOKE["SERVER_MAC"] if role == "server" else SMOKE["CLIENT_MAC"]
                if tcp:
                    lines = transcript(role)
                else:
                    lines = [SMOKE["BOOT"], f"Orbita OS: e1000 up at 00:07.0 mac={mac} link=true", SMOKE["GUI"]]
                serial.write_bytes(("\r\n".join(lines) + "\r\ndiagnostic byte: \xff\n").encode("latin1"))
                return Guest(role)

            with patch.object(SMOKE["subprocess"], "Popen", side_effect=launch):
                if launch_failure:
                    with self.assertRaisesRegex(OSError, "second guest"):
                        SMOKE["run"](args)
                    self.assertFalse((args.out / report).exists())
                elif change:
                    with self.assertRaisesRegex(RuntimeError, "input changed.*client disk"):
                        SMOKE["run"](args)
                    self.assertFalse((args.out / report).exists())
                    self.assertFalse(json.loads((args.out / "input-integrity.json").read_text())["unchanged"])
                elif late_fault:
                    with self.assertRaisesRegex(ValueError, "client: guest fault"):
                        SMOKE["run"](args)
                    self.assertFalse((args.out / report).exists())
                else:
                    SMOKE["run"](args)
                    proof = json.loads((args.out / report).read_text())
                    self.assertEqual(proof["input_integrity_verified"], verify)
                    self.assertEqual(proof["tcp_exercised"], tcp)
                    self.assertFalse((args.out / ("boot-evidence.json" if tcp else "tcp-evidence.json")).exists())
                    if tcp:
                        self.assertEqual(proof["guest_ips"], {"server": SMOKE["SERVER_IP"], "client": SMOKE["CLIENT_IP"]})
                        self.assertEqual(proof["challenge_sha256"], hashlib.sha256(bytes.fromhex(TOKEN)).hexdigest())
                        self.assertNotIn(TOKEN, (args.out / report).read_text())
                    self.assertTrue(proof["temporary_dir_removed"])
                    self.assertEqual(set(proof["guest_serial"]), {"server", "client"})
                    for role, evidence in proof["guest_serial"].items():
                        raw = (args.out / f"{role}.serial").read_bytes()
                        self.assertEqual(evidence, {
                            "bytes": len(raw), "sha256": hashlib.sha256(raw).hexdigest(),
                        })
                    self.assertNotEqual(proof["guest_serial"]["server"]["sha256"],
                                        proof["guest_serial"]["client"]["sha256"])
                    self.assertEqual((args.out / "input-integrity.json").exists(), verify)
            self.assertNotEqual(tmp_by_role["server"], tmp_by_role["client"])
            self.assertTrue(all(not p.parent.exists() for p in tmp_by_role.values()))
            if launch_failure:
                self.assertEqual(events, [("terminated", "server"), ("waited", "server")])
            else:
                self.assertEqual(events, [("terminated", "server"), ("terminated", "client"),
                                          ("waited", "server"), ("waited", "client")])

    def test_success_is_written_after_reaping_and_optional_integrity_check(self):
        for verify in (False, True):
            with self.subTest(verify=verify):
                self.exercise(verify=verify, change=False)

    def test_changed_input_never_produces_boot_success_report(self):
        self.exercise(verify=True, change=True)

    def test_second_launch_failure_reaps_first_then_removes_both_temp_dirs(self):
        self.exercise(verify=True, change=False, launch_failure=True)

    def test_late_fault_after_first_frame_is_not_reported_as_success(self):
        self.exercise(verify=True, change=False, late_fault=True)

    def test_tcp_success_records_final_byte_digests_and_challenge_hash(self):
        self.exercise(verify=True, change=False, tcp=True)

    def test_tcp_proof_is_not_written_if_inputs_changed_or_final_guest_faulted(self):
        self.exercise(verify=True, change=True, tcp=True)
        self.exercise(verify=True, change=False, late_fault=True, tcp=True)


class ImageInputTest(unittest.TestCase):
    def test_limits_and_file_types(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            image = root / "disk.img"
            image.write_bytes(b"guest")
            identity = SMOKE["image_identity"]
            self.assertEqual(identity(image, "disk", 5), (image.stat().st_dev, image.stat().st_ino))
            with self.assertRaisesRegex(ValueError, "size"):
                identity(image, "disk", 4)
            empty = root / "empty"
            empty.touch()
            with self.assertRaisesRegex(ValueError, "size"):
                identity(empty, "disk")
            alias = root / "link"
            alias.symlink_to(image)
            fifo = root / "fifo"
            os.mkfifo(fifo)
            for wrong in (alias, fifo, root):
                with self.subTest(wrong=wrong), self.assertRaisesRegex(ValueError, "regular file"):
                    identity(wrong, "disk")

    def test_small_input_proof_is_bounded_and_detects_changes(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            image = root / "guest.img"
            image.write_bytes(b"test-image")
            digest = SMOKE["image_digest"]
            verify = SMOKE["verify_unchanged"]
            before = {"guest disk": hashlib.sha256(b"test-image").hexdigest()}
            self.assertEqual(digest(image, "guest disk", 10), before["guest disk"])
            with self.assertRaisesRegex(ValueError, "size"):
                digest(image, "guest disk", 9)
            proof = root / "proof.json"
            verify(before, {"guest disk": image}, proof)
            self.assertEqual(json.loads(proof.read_text()),
                             {"before": before, "after": before, "unchanged": True})
            image.write_bytes(b"new-image!")
            changed = root / "changed.json"
            with self.assertRaisesRegex(RuntimeError, "input changed.*guest disk"):
                verify(before, {"guest disk": image}, changed)
            self.assertFalse(json.loads(changed.read_text())["unchanged"])
            with self.assertRaises(FileExistsError):
                verify(before, {"guest disk": image}, proof)

    def test_alias_rejected_before_launch_and_output_creation(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            server = root / "server.img"
            server.write_bytes(b"guest")
            client = root / "client.img"
            os.link(server, client)
            out = root / "output"
            with self.assertRaisesRegex(ValueError, "distinct"):
                SMOKE["run"](SimpleNamespace(challenge=TOKEN, server_disk=server,
                                            client_disk=client, out=out))
            self.assertFalse(out.exists())


class HostLinkTest(unittest.TestCase):
    def test_distinct_isolated_endpoints_and_roles(self):
        a, b = socket.socketpair()
        with a, b:
            self.assertNotEqual(a.fileno(), b.fileno())
            self.assertEqual(a.family, socket.AF_UNIX)
            a.sendall(b"check")
            self.assertEqual(b.recv(5), b"check")
            commands = [SMOKE["qemu_command"]("qemu", "code", "vars", "/tmp/guest,fat.img",
                                               "serial", role, sock.fileno())
                        for role, sock in (("server", a), ("client", b))]
            for i, (cmd, sock) in enumerate(zip(commands, (a, b))):
                self.assertEqual(cmd.count("-netdev"), 1)
                self.assertEqual(cmd[cmd.index("-netdev") + 1],
                                 f"socket,id=link,fd={sock.fileno()}")
                self.assertNotIn("hostfwd", str(cmd))
                self.assertEqual(cmd[cmd.index("-display") + 1], "none")
                self.assertEqual(cmd[cmd.index("-vga") + 1], ("none", "std")[i])
                self.assertIn("file=/tmp/guest,,fat.img,format=raw,snapshot=on", cmd)
            self.assertIn(SMOKE["SERVER_MAC"], str(commands[0]))
            self.assertIn(SMOKE["CLIENT_MAC"], str(commands[1]))


if __name__ == "__main__":
    unittest.main()
