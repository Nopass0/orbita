"""Reject premature, incomplete or misattributed ShareOut / CopyText events."""
from contextlib import redirect_stdout
import io
from pathlib import Path
import runpy
import sys
from types import SimpleNamespace
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    probe = runpy.run_path(str(Path(__file__).with_name("qemu-apk-shareout.py")))
finally:
    sys.path.pop(0)


SENDER = ((1800, 2, 2), (1800, 13, 17), (1800, 19, 22), (1800, 23, 28))
RECEIVER = ((1232, 2, 2), (1232, 22, 30))
COMPLETE = SENDER + RECEIVER


def serial(arm, events, extra=""):
    if arm:
        lines = ["Orbita Phone ARM64 EL1", probe["arm_fixture"].READY]
    else:
        lines = ["UEFI entry reached", "android offloaded to AP worker 0"]
    for pid, (code, calls, steps) in enumerate(events, 8):
        record = f"code={code} calls={calls} steps={steps}"
        lines.append(f"ARM64 APK EL0 {record}" if arm else
                     f"native: Android ring3 pid={pid} {record} elapsed_ms=7")
    return "\r\n".join([*lines, extra])


def check(arm, events, expected, extra=""):
    with redirect_stdout(io.StringIO()):
        probe["audit"](serial(arm, events, extra), arm, expected)


class ShareOut(unittest.TestCase):
    def test_only_the_install_boot_has_a_nic_and_downloads_the_two_apks(self):
        for arm in (True, False):
            site = SimpleNamespace(arm=arm, receiver=bytes(10128), sender=bytes(8461))
            network = ("ARM64 virtio-net\nARM64 DHCP bound\nARM64 HTTP status=200 bytes=10128\n"
                       "ARM64 HTTP status=200 bytes=8461" if arm else "network inventory pci_nics=1 ")
            online = serial(arm, (), ("ARM64 OrbitaFS restored=0 failed=0\n" if arm else "") + network)
            offline = serial(arm, COMPLETE, "ARM64 OrbitaFS restored=10 failed=0" if arm else
                             "network inventory pci_nics=0 ")
            with redirect_stdout(io.StringIO()):
                probe["check_boot"](online, site, True)
                probe["check_boot"](offline, site, False)
            for log, first in ((online.replace(network, ""), True), (offline + "\n" + network, False),
                               (online, False), (offline, True)):
                with self.subTest(arm=arm, install=first), self.assertRaises(RuntimeError):
                    probe["check_boot"](log, site, first)

    def test_install_review_cancel_and_pick_must_never_run_copytext(self):
        for arm in (True, False):
            for count in (0, 2, 3, 4):
                with self.subTest(arm=arm, count=count):
                    check(arm, SENDER[:count], count)
                    with self.assertRaises((RuntimeError, ValueError)):
                        check(arm, SENDER[:count] + RECEIVER, count)

    def test_both_clicks_must_use_the_sender_and_take_different_branches(self):
        for arm in (True, False):
            check(arm, COMPLETE, 6)
            for events in (SENDER[:3] + RECEIVER, SENDER[:3] + SENDER[2:3] + RECEIVER,
                           SENDER[:2] + SENDER[2:][::-1] + RECEIVER,
                           SENDER[:3] + ((1800, 22, 27),) + RECEIVER,
                           SENDER[:3] + ((1256, 23, 28),) + RECEIVER,
                           SENDER[:2] + RECEIVER + SENDER[2:], SENDER + RECEIVER[::-1],
                           COMPLETE + RECEIVER, COMPLETE[:-1] + ((1232, 22, 29),),
                           COMPLETE[:-1] + ((1800, 22, 30),)):
                with self.subTest(arm=arm, events=events), self.assertRaises(RuntimeError):
                    check(arm, events, 6)

    def test_resets_faults_and_incomplete_native_records_fail(self):
        for arm, bad in ((True, ("Orbita Phone ARM64 EL1", "ARM64 fault", "flushed=false",
                                 "ARM64 APK EL0 code=1720 calls=12")),
                         (False, ("UEFI entry reached", "Exception Type", "native: Android ring3"))):
            for extra in (*bad, "PANIC:"):
                with self.subTest(arm=arm, extra=extra), self.assertRaises((RuntimeError, ValueError)):
                    check(arm, COMPLETE, 6, extra)


if __name__ == "__main__":
    unittest.main()
