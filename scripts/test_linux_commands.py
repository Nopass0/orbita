"""Verify the guest proof against duplicate events and ambiguous outputs."""
from pathlib import Path
import runpy
import sys
import unittest

sys.path.insert(0, str(Path(__file__).parent))
probe = runpy.run_path(str(Path(__file__).with_name("qemu-linux-commands.py")))
check = probe["check"]


class DynamicCommands(unittest.TestCase):
    def setUp(self):
        self.log = ("Orbita OS: UEFI entry reached\n"
                    "native: ORBIMG command pid=8 bytes=12345 sdk=0 network=offline exit=0 "
                    "calls=84 timers=2 enosys=0 stdout=14 stderr=0 elapsed_ms=31\r\n"
                    "native: ORBIMG command pid=9 bytes=33456 sdk=0 network=offline exit=7 "
                    "calls=75 timers=1 enosys=0 stdout=5 stderr=4 elapsed_ms=52\r\n")
        self.runs = [("hello", b"Hello, world!\n"), ("streams", b"good\n")]
        self.sizes = {"hello": 12345, "dash": 33456}

    def test_short_name_does_not_accidentally_execute_shell_cat_or_sdk_hello(self):
        for name in ("cat", "ls", "uname", "gawk", "hello", "jq"):
            self.assertEqual(probe["executable"](name, False), f"/pkg/{name}.orbimg")
            expected = f"run {name}" if name in ("cat", "ls", "uname") else name
            self.assertEqual(probe["executable"](name, True), expected)

    def test_requires_matching_process_counters_and_independent_redirects(self):
        rows = check(self.log, self.runs, self.sizes)
        self.assertEqual([r["case"] for r in rows], ["hello", "streams"])
        self.assertEqual(rows[1]["elapsed_ms"], 52)
        for log in [
            self.log + self.log, self.log + "native: ORBIMG command pid=",
            self.log + "desktop: load elf pid=7", self.log + "native: ORBIMG console bytes=42",
            self.log + "Exception Type", self.log + "unowned frame", self.log + "[app] elf:",
            self.log.replace("pid=9", "pid=8"), self.log.replace("exit=7", "exit=0"),
            self.log.replace("sdk=0", "sdk=1"), self.log.replace("network=offline", "network=tcp"),
            self.log.replace("stdout=14", "stdout=15"), self.log.replace("stderr=4", "stderr=0"),
            self.log.replace("calls=84", "calls=0"), self.log.replace("enosys=0", "enosys=1"),
            self.log.replace("bytes=12345", "bytes=12346"),
        ]:
            with self.assertRaises(ValueError):
                check(log, self.runs, self.sizes)
        for bad in (b"bad\ngood\n", b"fake\n", b"good"):
            with self.assertRaises(ValueError):
                check(self.log, [self.runs[0], ("streams", bad)], self.sizes)

    def test_fixed_command_requires_the_right_main_member_and_absolute_address(self):
        import struct
        header = bytearray(128)
        struct.pack_into("<II4s8sI", header, 16, 4, 8000, b"gawk", b"ORBIMG\x03\x01", 0x407e70)
        struct.pack_into("<I", header, 68, 0x400000)
        fixed = probe["fixed_primary"]
        self.assertEqual(fixed(header, "gawk"), 0x400000)
        for pos, value in [(16, 1), (20, 0), (24, 0), (28, 0), (36, 0), (68, 0), (68, 0x400001),
                           (68, 0x500000), (68, 0x100000), (36, 160 << 20)]:
            bad = bytearray(header)
            struct.pack_into("<I", bad, pos, value)
            with self.assertRaises(ValueError):
                fixed(bad, "gawk")
        with self.assertRaises(ValueError):
            fixed(header[:81], "gawk")

    def test_correct_length_alone_does_not_confirm_a_version(self):
        self.sizes["bc"] = self.sizes["hello"]
        log = "\n".join(self.log.splitlines()[:2]) + "\n"
        data = b"bc 1.07.1\nCopyright Free Software Foundation\n"
        log = log.replace("stdout=14", f"stdout={len(data)}")
        rows = check(log, [("bc", data)], self.sizes)
        self.assertEqual(rows[0]["case"], "bc")
        for bad in (data.replace(b"bc", b"xx"), data.replace(b"Free", b"Fake")):
            with self.assertRaises(ValueError):
                check(log, [("bc", bad)], self.sizes)
