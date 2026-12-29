"""Exercise Pocket evidence checks without a guest, network or personal profile."""
from contextlib import redirect_stdout, redirect_stderr
import hashlib
import io
from pathlib import Path
import runpy
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import patch


HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
try:
    fixture = runpy.run_path(str(HERE / "qemu-apk-devices.py"))
finally:
    sys.path.pop(0)


def arguments(*argv):
    with patch.object(sys, "argv", ["phone", "--out", "test", *argv]), redirect_stderr(io.StringIO()):
        return fixture["arguments"]()


def log(online, events=()):
    boot = ["Orbita Phone ARM64 EL1", fixture["arm_fixture"].READY]
    if online:
        boot.extend(["ARM64 virtio-net", "ARM64 DHCP bound"])
    return "\r\n".join(boot + [f"ARM64 APK EL0 code={code} calls={calls} steps={steps}"
                              for code, calls, steps in events]) + "\r\n"


def inspect(text, *, offline=False, review=False):
    with redirect_stdout(io.StringIO()):
        return fixture["arm_events"](text, offline=offline, review_only=review)


class DeviceTests(unittest.TestCase):
    def test_arm_pocket_does_not_redirect_other_device_scenarios(self):
        args = arguments("--pocket", "--arm")
        self.assertTrue(args.arm)
        self.assertEqual((args.example, args.cpus), ("pocket", 1))
        for scenario, name in [("--pocket", "pocket"), ("--battery", "charge"), ("--bytes", "bytes")]:
            args = arguments(scenario)
            self.assertFalse(args.arm)
            self.assertEqual(args.example, name)
        with self.assertRaises(SystemExit):
            arguments("--arm", "--route")
        with self.assertRaises(SystemExit):
            arguments("--cpus", "2", "--pocket")

    def test_record_is_bound_to_the_downloaded_apk_and_counter(self):
        site = SimpleNamespace(body=(fixture["pin"]["FIXTURES"] / "pocket" / "Pocket.apk").read_bytes())
        prefix = b"ORBPREF\x02\x11dev.orbita.pocket" + hashlib.sha256(site.body).digest()
        nodes = b"\x00\x02\x08settings\x00\x14settings/counter.bin\x01\x01\x00"
        for counter in (1, 2):
            expected = prefix + nodes + bytes([counter])
            self.assertEqual(len(expected), 95)
            self.assertEqual(fixture["pocket_record"](site, counter), expected)

    def test_install_and_restore_wait_for_open_and_require_native_computation(self):
        events = [(2000, 2, 2), (2000, 17, 23), (2000, 23, 41)]
        for online in (True, False):
            self.assertIsNone(inspect(log(online), offline=not online, review=True))
            self.assertEqual(inspect(log(online, events), offline=not online), events)
            with self.assertRaises(RuntimeError):
                inspect(log(online, events[:1]), offline=not online, review=True)
            for bad in [events[:1], events[:2], events[1:], events * 2,
                        [(2000, 2, 2), (2000, 10, 10), (2000, 10, 10)],
                        [(2000, 4, 4), *events[1:]], [*events[:2], (2000, 1, 2)],
                        [*events[:2], (2048, 23, 41)], [*events[:2], (2000, 100, 10)]]:
                with self.assertRaises(RuntimeError):
                    inspect(log(online, bad), offline=not online)

    def test_unexpected_restart_write_failure_or_network_state_is_rejected(self):
        events = [(2000, 2, 2), (2000, 17, 23), (2000, 23, 41)]
        for online in (True, False):
            with self.assertRaises(RuntimeError):
                inspect(log(online, events), offline=online)
            for marker in ("ARM64 panic", "ARM64 fault", "disk error", "flushed=false",
                           "Orbita Phone ARM64 EL1", "ARM64 APK EL0 code=unknown"):
                with self.assertRaises(RuntimeError):
                    inspect(log(online, events) + marker, offline=not online)
        with self.assertRaises(RuntimeError):
            inspect(log(False, events) + "ARM64 virtio-net", offline=True)


if __name__ == "__main__":
    unittest.main()
