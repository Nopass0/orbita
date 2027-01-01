"""No guest or external sockets. Exercise the timed peer, harness and receipts."""
from pathlib import Path
import struct
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

import desktop_files_tcp as tcp
import desktop_tcp_peer as link
import frame_timing
import gui_fixture
import test_elf_ready
from test_qemu_desktop_usb import BOOT, OPEN

CLOSE = "desktop job wayland exit=0 slices=19 pid=2 ap_ticks=0 ap_calls=0\n"


class FilesNetwork(unittest.TestCase):
    def test_activity_requires_the_current_native_window_and_the_right_process(self):
        start = dict.fromkeys(tcp.profile.FIELDS, 1)
        start.update(pid=4, system_bytes=tcp.CLIENT["SYSTEM"][0], transfer_us=0,
                     accepted_us=10, submitted_us=11)
        prefix = ("desktop: native window opened wayland pid=4 mount_ms=1\nusb-open:" +
                  "".join(f" {k}={start[k]}" for k in tcp.profile.FIELDS) + "\n")
        row = ("usb-work: pid=4" + "".join(f" {k}=0" for k in tcp.work.NUMERIC[1:]) +
               " samples=1,0,0,0,0,0,0 top=0/0" + ",0/0" * 7 + "\n")
        self.assertEqual(tcp.launch_counters("", 4), {})
        self.assertEqual(tcp.launch_counters(prefix, 4), dict(guest_start=start))
        result = tcp.launch_counters(prefix + row, 4)
        self.assertEqual(result["guest_work"]["samples"]["client"], 1)
        for broken in (row, row + prefix, prefix + row * 2, prefix + row[:-1],
                       prefix + row.replace("pid=4", "pid=3")):
            with self.assertRaises(ValueError):
                tcp.launch_counters(broken, 4)

    def test_local_peer_timestamps_first_attempt_and_payload_exactly_once(self):
        frames = test_elf_ready.DesktopLink()
        frames.setUp()
        peer = link.Peer(clock=Mock(side_effect=[101, 304]))
        packet = bytearray(300)
        packet[:3] = b"\x01\x01\x06"
        packet[28:34] = frames.local
        packet[236:243] = link.COOKIE + bytes((53, 1, 3))
        udp = struct.pack("!HHHH", 68, 67, 8+len(packet), 0) + packet
        peer.answer(link.ipv4(link.MAC, bytes(4), link.BROADCAST, 17, udp)[:6] +
                    frames.local + link.ipv4(link.MAC, bytes(4), link.BROADCAST, 17, udp)[12:])
        tcp.quiet(peer.totals, dict.fromkeys(tcp.TRAFFIC, 0))
        syn = frames.segment(2, 42, 0)
        answer = peer.answer(syn)
        ack = int.from_bytes(answer[38:42], "big") + 1
        peer.answer(syn)
        peer.answer(frames.segment(16, 43, ack))
        with self.assertRaises(ValueError):
            tcp.transport(peer.totals, 100, 306)
        payload = frames.segment(24, 43, ack, b"example")
        peer.answer(payload)
        peer.answer(payload)
        self.assertEqual(tcp.transport(peer.totals, 100, 306), dict(
            connected=1, received_bytes=7, action_to_first_syn_ns=1, action_to_first_payload_ns=204))
        baseline = peer.totals.copy()
        for bad in [dict(leases=0), dict(first_syn_ns=100), dict(first_data_ns=307),
                    dict(syn=0), dict(established=0), dict(data=0)]:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                tcp.transport(baseline | bad, 100, 306)
        # A second process reusing the same four-tuple is still a new attempt.
        peer.answer(syn)
        with self.assertRaises(ValueError):
            tcp.quiet(peer.totals, baseline)

    def test_native_window_elapsed_time_uses_one_guest_clock_and_pid(self):
        pid, times = tcp.guest_launch(BOOT, BOOT+OPEN, None)
        self.assertEqual(pid, 2)
        self.assertEqual(times, dict(prepare_to_load=2, load_to_window=2, prepare_to_window=4))
        same = OPEN.replace("mount_ms=4", "mount_ms=2")
        self.assertEqual(tcp.guest_launch(BOOT, BOOT+same, None)[1]["load_to_window"], 0)
        prior = BOOT+OPEN+CLOSE
        second = OPEN.replace("pid=2", "pid=7").replace("mount_ms=4", "mount_ms=90")
        self.assertEqual(tcp.guest_launch(prior, prior+second, 2)[1]["load_to_window"], 88)
        for field in ("01", "1", "-1", "2.0", "0"*19, "8"*20, "4 extra"):
            with self.subTest(field=field), self.assertRaises(ValueError):
                tcp.guest_launch(BOOT, BOOT+OPEN.replace("mount_ms=4", "mount_ms="+field), None)

    def test_second_open_requires_earlier_owner_exit_and_new_window(self):
        self.assertEqual(tcp.owner(BOOT, BOOT+OPEN, None), 2)
        second = OPEN.replace("pid=2", "pid=7")
        prior = BOOT+OPEN+CLOSE
        self.assertEqual(tcp.owner(prior, prior+second, 2), 7)
        for bad in [BOOT+OPEN, prior+CLOSE, prior.replace("exit=0", "exit=139"),
                    prior.replace("wp=true", "wp=false"), prior+"PANIC: guest reset\n"]:
            with self.subTest(log=bad), self.assertRaises(ValueError):
                tcp.owner(bad, bad+second, 2)
        for extra in [OPEN, second+second, second.replace("pid=7 mount", "pid=2 mount")]:
            with self.subTest(extra=extra), self.assertRaises(ValueError):
                tcp.owner(prior, prior+extra, 2)

    def test_first_visible_client_frame_is_not_the_progress_window_or_confirmation(self):
        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            samples = iter([("progress", 10), ("app", 25), ("app", 90_000_000)])

            def capture(name, **options):
                self.assertEqual(options, dict(settle=False, timed=True))
                frame, at = next(samples)
                (out / f"desktop-{name}.ppm").write_text(frame+str(at))
                return frame, frame_timing.Sample(at, at+4)

            with patch.object(tcp.time, "sleep"):
                _, _, edges = tcp.stable(capture, out, "welcome", lambda v: v == "app", Mock(), 5)
            self.assertEqual(edges, dict(lower_ns=5, previous_end_ns=9, accepted_start_ns=20, upper_ns=24))
            self.assertEqual((out / "desktop-welcome.ppm").read_text(), "app25")

    def test_quick_reopen_requires_two_matching_physical_selections_after_close(self):
        target = (760, 331)
        detect = Mock(side_effect=[ValueError("still covered"), target, (889, 331),
                                   target, ValueError("animation"), target, target])
        capture = Mock(side_effect=range(7))
        with patch.dict(tcp.USB["FILES"], selected_tile=detect), patch.object(tcp.time, "sleep"):
            self.assertEqual(tcp.closed_tile(capture, target), target)
        self.assertEqual(capture.call_count, 7)
        for call in capture.call_args_list:
            self.assertEqual(call.args, ("closed",))
            self.assertEqual(call.kwargs, {"settle": False})
        self.assertEqual([call.args[0] for call in detect.call_args_list], list(range(7)))

    def test_quick_reopen_stops_if_the_original_selection_does_not_return(self):
        for result in ((889, 331), ValueError("missing")):
            with patch.dict(tcp.USB["FILES"], selected_tile=Mock(side_effect=[result, result])), \
                    patch.object(tcp.time, "sleep"), patch.object(tcp.time, "monotonic", side_effect=[0, 1, 2, 300]):
                with self.assertRaises(TimeoutError):
                    tcp.closed_tile(Mock(), (760, 331))

    def test_cache_reports_are_bounded_and_belong_to_the_current_owner(self):
        row = "usb-reopen: pid=3 network=0 bytes=2097152 matched=1 bound=1 free_mib=192"
        self.assertIsNone(tcp.reopen_row("unrelated", 3, False))
        self.assertEqual(tcp.reopen_row(row, 3, False), dict(
            network=0, bytes=2097152, matched=1, bound=1, free_mib=192))
        for line in (row + "\n" + row, row + " path=extra", row.replace("pid=3", "pid=2"),
                     row.replace("network=0", "network=1"), row.replace("matched=1", "matched=0"),
                     row.replace("2097152", "0"), row.replace("2097152", "134217729"),
                     row.replace("192", "191"), row.replace("192", "3073")):
            with self.subTest(line=line), self.assertRaises(ValueError):
                tcp.reopen_row(line, 3, False)

    def test_cache_offer_can_be_dropped_due_to_pressure_or_before_offline_open(self):
        offered = "usb-reopen: pid=2 network=1 bytes=2097152 matched=1 bound=0 free_mib=180"
        self.assertEqual(tcp.reopen_row(offered, 2, True)["bound"], 0)
        empty = "usb-reopen: pid=3 network=0 bytes=0 matched=0 bound=0 free_mib=1024"
        self.assertEqual(tcp.reopen_row(empty, 3, False)["bytes"], 0)
        with self.assertRaises(ValueError):
            tcp.reopen_row(offered.replace("matched=1", "matched=0"), 2, True)

    def test_only_an_empty_offline_owner_can_report_one_expired_or_pressured_slot(self):
        first = "usb-pruned: pid=5 age_ms=29999 reset=0 free_mib=191"
        empty = dict(bytes=0, matched=0, bound=0)
        self.assertIsNone(tcp.removal_row("unrelated", 5, False, empty))
        self.assertEqual(tcp.removal_row(first, 5, False, empty)["free_mib"], 191)
        late = first.replace("191", "192").replace("29999", "30000")
        self.assertEqual(tcp.removal_row(late, 5, False, empty)["age_ms"], 30000)
        reset = late.replace("30000", "0").replace("reset=0", "reset=1")
        self.assertEqual(tcp.removal_row(reset, 5, False, empty)["reset"], 1)
        for invalid in (first.replace("191", "192"), late.replace("192", "3073"),
                        first + "\n" + first, late.replace("reset=0", "reset=1"),
                        first.replace("reset=0", "reset=2"), first + " extra=0", first.replace("pid=5", "pid=6")):
            with self.assertRaises(ValueError):
                tcp.removal_row(invalid, 5, False, empty)
        for bad in (None, dict(empty, bytes=1), dict(empty, matched=1), dict(empty, bound=1)):
            with self.assertRaises(ValueError):
                tcp.removal_row(first, 5, False, bad)
        with self.assertRaises(ValueError):
            tcp.removal_row(first, 5, True, empty)

    def test_consent_defaults_to_cancel(self):
        for online in (False, True):
            key, capture = Mock(), Mock()
            with patch.object(tcp.time, "sleep"), patch.dict(tcp.USB["FILES"], selected_tile=lambda _: (7, 5)):
                tcp.consent(Mock(), (7, 5), key, capture, online)
            keys = [call.args[0] for call in key.call_args_list]
            self.assertEqual(keys, ["home", "down", "down", "right", "down" if online else "ret"])
            self.assertEqual(capture.call_args_list[0].args, ("consent" if online else "cancel",))

    def test_usb_still_rejects_external_or_combined_transports(self):
        for bad in [dict(network=True), dict(pass_fds=(7,)), dict(devices=("-nic", "user")),
                    dict(record_usb=True), dict(usb_boot=False), dict(reboot=Mock()), dict(tls_peer_port=7)]:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                gui_fixture.run(SimpleNamespace(pkg=Mock()), Mock(), **(dict(usb_boot=True, usb_tcp=True) | bad))

    def test_usb_process_only_inherits_its_local_socket(self):
        with TemporaryDirectory() as tmp, patch.object(gui_fixture.subprocess, "Popen") as spawn, \
                patch.dict(gui_fixture.gui, Qmp=Mock()):
            base = Path(tmp)
            file = base / "firmware"
            file.write_bytes(b"local")
            args = SimpleNamespace(code=file, vars=file, qemu="true", pkg=Mock(),
                                   verifier=file, out=base / "proof")
            exercise = Mock()
            gui_fixture.run(args, exercise, usb_boot=True, usb_tcp=True)
            cmd = spawn.call_args.args[0]
            fd, = spawn.call_args.kwargs["pass_fds"]
            self.assertIn(f"socket,id=link,fd={fd}", cmd)
            self.assertEqual(cmd.count("-netdev"), 1)
            self.assertNotIn("-nic", cmd)
            self.assertFalse(any("user,id=" in item for item in cmd))
            self.assertIn("file=packages.img,format=raw,if=none,id=pkg,readonly=on", cmd)
            self.assertEqual(exercise.call_args.kwargs["counters"]["attempts"], 0)

    def test_workflow_has_separate_release_variant_and_public_artifacts(self):
        root = Path(__file__).resolve().parents[1]
        flow = (root / ".github/workflows/source-desktop.yml").read_text().split("      - name: ")
        private = [step for step in flow if "inputs.release_pair == 'files-tcp'" in step
                   or "if: startsWith(inputs.release_pair, 'files-tcp')" in step]
        self.assertEqual(len(private), 5)
        build, launch, convert, failed, save = private
        for step in (convert, failed):
            self.assertIn("failure()", step)
            self.assertNotIn("always()", step)
        self.assertIn("target/files-tcp/{control,online}/failure.ppm", convert)
        self.assertIn("name: telegram-files-tcp-failure", failed)
        self.assertIn("retention-days: 1", failed)
        self.assertEqual(failed.split("path: ", 1)[1].strip(), "target/files-tcp/*/failure.png")
        self.assertIn("cargo desktop-usb", build)
        self.assertNotIn("test-kit", build)
        self.assertIn("--program target/Telegram", launch)
        self.assertIn("--efi target/desktop-files-tcp.efi --system target/desktop.tar", launch)
        self.assertIn("success()", save)
        self.assertIn("target/files-tcp/*/results.json", save)
        self.assertIn("target/files-tcp/*/desktop-*.png", save)
        self.assertFalse(any(term in save for term in ("serial", ".log", ".efi", ".ppm", ".img", ".tar")))


if __name__ == "__main__":
    unittest.main()
