"""Negative controls for the x86-64 desktop pair guest test."""
from pathlib import Path
import runpy
import sys
import unittest

sys.path.insert(0, str(Path(__file__).parent))
probe = runpy.run_path(str(Path(__file__).with_name("qemu-wayland-pair.py")))
check, coverage = probe["check"], probe["coverage"]

PAIR = ("linux: desktop pair attempts=25 completed=20 overlap=17 "
        "peer_syscalls=12 peer_timers=8 failures=0\r\n")
SERIAL = ("linux: desktop pair attempts=0 completed=0 overlap=0 "
          "peer_syscalls=0 peer_timers=0 failures=0\r\n")


def boot(cpus):
    return ("Orbita OS: UEFI entry reached\r\n"
            f"Orbita OS: smp AP bring-up started_cpus={cpus} firmware_aps={cpus-1}\r\n")


def session(pid, pair=PAIR):
    return (f"desktop: load wayland pid={pid} mapping+image=1ms sdk_pages=0\r\n"
            "linux: Wayland mapped private root sdk=0 network=offline name=orb-pair elapsed_ms=9\r\n"
            "linux: Wayland desktop decorations negotiated\r\n"
            "linux: Wayland view presented 960x600 elapsed_ms=116\r\n"
            f"desktop: native window opened wayland pid={pid} mount_ms=118\r\n"
            "linux: Wayland view updated after pointer input\r\n"
            "linux: Wayland view updated after pointer input\r\n"
            "linux: Wayland stop elapsed_ms=9250 calls=412 timers=104 enosys=0 clients=1 "
            "protocol_errors=0 frames=3 releases=3 notices=0 last=none\r\n"
            f"{pair}desktop job wayland exit=0 slices=66 pid={pid} ap_ticks=0 ap_calls=0\r\n")


class PairChecks(unittest.TestCase):
    def test_repeated_jobs_and_controls(self):
        for cpus in (1, 2, 4):
            rows = check(boot(cpus) + session(7, SERIAL), 1, "serial", cpus)
            self.assertEqual(rows[0]["pair"]["completed"], 0)
            if cpus > 1:
                rows = check(boot(cpus) + session(7) + session(9), 2, "pair", cpus)
                self.assertEqual([r["pid"] for r in rows], [7, 9])
                self.assertEqual(rows[1]["pair"]["overlap"], 17)

    def test_wrong_topology_or_execution_mode(self):
        for actual, cpus, mode, pair in [
            (1, 1, "pair", PAIR), (2, 4, "pair", PAIR), (1, 2, "serial", SERIAL),
            (4, 4, "serial", PAIR), (2, 2, "pair", SERIAL),
            (1, 1, "serial", SERIAL.replace("attempts=0", "attempts=1")),
        ]:
            with self.subTest(actual=actual, cpus=cpus, mode=mode), self.assertRaises(ValueError):
                check(boot(actual) + session(7, pair), 1, mode, cpus)

    def test_intersection_and_both_stop_kinds_required(self):
        for old, new in [
            ("attempts=25", "attempts=19"), ("overlap=17", "overlap=0"),
            ("overlap=17", "overlap=21"), ("failures=0", "failures=1"),
            ("peer_timers=8", "peer_timers=7"), ("completed=20", "completed=bad"),
            ("peer_syscalls=12 peer_timers=8", "peer_syscalls=0 peer_timers=20"),
            ("peer_syscalls=12 peer_timers=8", "peer_syscalls=20 peer_timers=0"),
            ("timers=104", "timers=7"), ("calls=412", "calls=10"),
            ("failures=0", "failures=0 extra=1"),
        ]:
            with self.subTest(new=new), self.assertRaises(ValueError):
                check(boot(2) + session(7).replace(old, new), 1, "pair", 2)

    def test_reports_must_belong_to_the_right_job(self):
        for jobs in [session(7, PAIR * 2) + session(8, ""), session(7, "") + PAIR + session(8),
                     session(7) + session(7), session(7) + session(8, SERIAL)]:
            with self.assertRaises(ValueError):
                check(boot(2) + jobs, 2, "pair", 2)

    def test_frames_input_and_private_lifecycle(self):
        for old, new in [
            ("releases=3", "releases=2"), ("frames=3", "frames=4"), ("clients=1", "clients=2"),
            ("exit=0", "exit=139"), ("sdk_pages=0", "sdk_pages=1"), ("enosys=0", "enosys=1"),
            ("orb-pair", "weston-simple-shm"), (probe["UPDATE"], "other frame"),
            ("offline", "tcp"), ("protocol_errors=0", "protocol_errors=1"),
        ]:
            with self.subTest(new=new), self.assertRaises(ValueError):
                check(boot(2) + session(7).replace(old, new, 1), 1, "pair", 2)

    def test_only_solid_expected_state_counts(self):
        def frame(color):
            return (240, 160, color.to_bytes(3, "big") * (240 * 160))

        serial, parallel = probe["COLORS"]["serial"], probe["COLORS"]["pair"]
        for color in set(serial + parallel):
            self.assertEqual(coverage(frame(color), color), 1)
        for before, after in zip(serial[1:], parallel[1:]):
            self.assertEqual(coverage(frame(before), after), 0)
        self.assertEqual(coverage(frame(parallel[0]), parallel[1]), 0)
        self.assertEqual(coverage(frame(parallel[1]), parallel[2]), 0)
        data = bytearray(frame(0)[2])
        data[:3] = parallel[1].to_bytes(3, "big")
        self.assertLess(coverage((240, 160, data), parallel[1]), .01)
