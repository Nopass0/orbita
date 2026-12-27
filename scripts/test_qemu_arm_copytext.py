"""Reject misleading serial evidence for the two CopyText boots."""
from contextlib import redirect_stdout
import io
from pathlib import Path
import runpy
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    probe = runpy.run_path(str(Path(__file__).with_name("qemu-arm-copytext.py")))
finally:
    sys.path.pop(0)


START = ("Orbita Phone ARM64 EL1 dtb=0x48000000",
         "ARM64 APK EL0 ready SVC=ok kernel=private text=RX slots=RW-NX guard=ok")
NETWORK = ("ARM64 virtio-net 52:54:00:12:34:56", "ARM64 DHCP bound",
           "ARM64 HTTP status=200 bytes=10128")
FRESH = "ARM64 OrbitaFS restored=0 failed=0"
RESTORED = "ARM64 OrbitaFS restored=10 failed=0"
INIT = "ARM64 APK EL0 code=1024 calls=2 steps=2"
CREATE = "ARM64 APK EL0 code=1024 calls=22 steps=30"


def audit(online, *lines):
    with redirect_stdout(io.StringIO()):
        probe["check_boot"]("\r\n".join((*START, *lines)), online=online)


class CopyTextBoots(unittest.TestCase):
    def test_only_the_install_boot_may_request_the_exact_release(self):
        audit(True, FRESH, *NETWORK)
        for network in (NETWORK[:-1], NETWORK + NETWORK[-1:],
                        (*NETWORK[:-1], NETWORK[-1].replace("10128", "10127")),
                        (*NETWORK, INIT), (*NETWORK, INIT, CREATE)):
            with self.subTest(network=network), self.assertRaises(RuntimeError):
                audit(True, FRESH, *network)

    def test_cold_boot_needs_a_restored_volume_and_no_network(self):
        audit(False, RESTORED, INIT, CREATE)
        for state in ((FRESH,), (), (RESTORED, RESTORED), (RESTORED.replace("failed=0", "failed=1"),),
                      *((RESTORED, line) for line in NETWORK)):
            with self.subTest(state=state), self.assertRaises(RuntimeError):
                audit(False, *state, INIT, CREATE)

    def test_one_constructor_and_one_metered_handler_from_the_same_image(self):
        for events in ((), (INIT,), (CREATE, INIT), (INIT, CREATE, CREATE),
                       (INIT, CREATE.replace("1024", "2048")),
                       (INIT, CREATE.replace("calls=22", "calls=21")),
                       (INIT, CREATE.replace("steps=30", "steps=22")),
                       (INIT.replace("1024", "7"), CREATE.replace("1024", "7"))):
            with self.subTest(events=events), self.assertRaises(RuntimeError):
                audit(False, RESTORED, *events)

    def test_failed_flush_fault_or_reset_cannot_pass_either_phase(self):
        for failure in ("ARM64 OrbitaFS batch=1 flushed=false", "ARM64 fault", START[0]):
            for online, lines in ((True, (FRESH, *NETWORK)), (False, (RESTORED, INIT, CREATE))):
                with self.subTest(failure=failure, online=online), self.assertRaises(RuntimeError):
                    audit(online, *lines, failure)


if __name__ == "__main__":
    unittest.main()
