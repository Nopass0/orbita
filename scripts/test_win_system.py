"""Host contracts for the native Windows system report in Orbita."""
from pathlib import Path
import runpy
import unittest

SYSTEM = runpy.run_path(str(Path(__file__).with_name("qemu-win-system.py")))
check_output = SYSTEM["check_output"]
check_process = SYSTEM["check_process"]

WIN64 = b"""Windows x64  arch 9  native 9
CPU 4  mask 0xF  type 8664 / 8664
Page 4096  granularity 65536
First 0x280000000000  last 0x28000BFFFFFF
VirtualAlloc 0x280004000000
CPUID 0x906EA  family 6  revision 0x9E0A"""
WIN32 = b"""Windows x86  arch 0  native 9
CPU 1  mask 0x1  type 586 / 8664
Page 4096  granularity 65536
First 0x200000  last 0x9FFFFFF
VirtualAlloc 0x4000000
CPUID 0xA60F12  family 25  revision 0x6102"""
SINGLE = """Orbita OS: orbitafs medium=0
[app] Orbita OS 0.1.0 x86_64-uefi | renderer=software-framebuffer | cpus=1 | heap_pages=65536
"""
PARALLEL = SINGLE + """Orbita OS: smp AP bring-up started_cpus=4 firmware_aps=3
Orbita OS: smp parallel self-test workers=3 completed=2 foreign_cpus=2 checksum_ok=true
[app] Orbita OS 0.1.0 x86_64-uefi | renderer=software-framebuffer | cpus=4 | heap_pages=65536
"""
SHORT = "native: PE32 ring3 pid=5 imports=9 calls=9\n"
EXIT = "native: Windows ring3 pid=5 calls=9 exit=0 load_ms=12 run_ms=8 peak_threads=1 unknown=0\n"


class WindowsSystemTests(unittest.TestCase):
    def test_both_abis_and_extended_signature_fields(self):
        check_output(WIN64, cpus=4, short=False)
        check_output(WIN32, cpus=1, short=True)
        check_output(WIN64.replace(b"CPU 4  mask 0xF", b"CPU 1  mask 0x1"), cpus=1, short=False)
        check_output(WIN32.replace(b"CPU 1  mask 0x1", b"CPU 4  mask 0xF"), cpus=4, short=True)

    def test_report_requires_exact_limits_mask_alignment_and_signature(self):
        for key in (b"native 9", b"arch 9", b"CPU 4", b"mask 0xF", b"8664", b"4096",
                    b"65536", b"0x280000000000", b"0x28000BFFFFFF", b"0x280004000000",
                    b"0x906EA", b"family 6", b"revision 0x9E0A"):
            with self.subTest(key=key), self.assertRaises(RuntimeError):
                check_output(WIN64.replace(key, key[:-1] + b"3"), cpus=4, short=False)
        for data in (b"", WIN32 + b" ", WIN32[:-1], WIN64):
            with self.subTest(data=data), self.assertRaises(RuntimeError):
                check_output(data, cpus=1, short=True)

    def test_matching_kernel_summary_and_native_process(self):
        for log, cpus in ((SINGLE, 1), (PARALLEL, 4)):
            for short in (False, True):
                self.assertIsNone(check_process(log, cpus=cpus, short=short, complete=False))
                done = log + (SHORT if short else "") + EXIT
                self.assertEqual(check_process(done, cpus=cpus, short=short, complete=True), 5)

    def test_wrong_processor_count_and_incomplete_ap_startup_are_rejected(self):
        for bad in (SINGLE, PARALLEL.replace("started_cpus=4", "started_cpus=3"),
                    PARALLEL.replace("firmware_aps=3", "firmware_aps=4"),
                    PARALLEL.replace("workers=3", "workers=1"),
                    PARALLEL.replace("checksum_ok=true", "checksum_ok=false"),
                    PARALLEL.replace("cpus=4 |", "cpus=1 |")):
            with self.subTest(bad=bad), self.assertRaises(RuntimeError):
                check_process(bad, cpus=4, short=False, complete=False)

    def test_wrong_caller_or_process_and_other_execution_paths_are_rejected(self):
        for bad in (SHORT + EXIT, EXIT + EXIT, EXIT.replace("calls=9", "calls=8"),
                    EXIT.replace("exit=0", "exit=15"), EXIT.replace("unknown=0", "unknown=1"),
                    "desktop: builtin terminal opened\n" + EXIT, "compat offloaded\n" + EXIT):
            with self.subTest(bad=bad), self.assertRaises(RuntimeError):
                check_process(SINGLE + bad, cpus=1, short=False, complete=True)
        for bad in (EXIT, SHORT.replace("pid=5", "pid=6") + EXIT):
            with self.subTest(bad=bad), self.assertRaises(RuntimeError):
                check_process(SINGLE + bad, cpus=1, short=True, complete=True)
        with self.assertRaises(RuntimeError):
            check_process(SINGLE + EXIT, cpus=1, short=False, complete=False)


if __name__ == "__main__":
    unittest.main()
