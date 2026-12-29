"""Offline validation of the cold desktop test. No third-party binaries required."""
from pathlib import Path
import hashlib
import runpy
import tempfile
import unittest

API = runpy.run_path(str(Path(__file__).with_name("qemu-desktop-file.py")))
BOOT = """Orbita OS: UEFI entry reached
desktop-volume: programs=1 deferred=true
desktop: builtin terminal opened window=1
"""
TRACE = BOOT + """packages: acquisition bytes=279234536 cluster=5 read_us=9900 finish_us=45 begin_us=1000
packages: read on demand bytes=279234536 cluster=5
native: Linux ring3 pid=1 calls=8 exit=0 load_ms=17 run_ms=6 peak_threads=1 unknown=0
desktop-reader: pid=1 status=0 bytes=279234536 metadata=4041 begin_us=11000 stopped_us=12300
packages: acquisition bytes=51363840 cluster=34092 read_us=7740 finish_us=5 begin_us=12700
packages: read on demand bytes=51363840 cluster=34092
desktop-source: reader=1 prefix=736 regions=3 imports=32767 system_bytes=51363840 checked_us=12600 loaded_us=20500 ready_us=22000
desktop: load wayland pid=2 mapping+image=4ms sdk_pages=0
desktop-source: queued pid=2 time_us=22120
linux: Wayland mapped private root sdk=0 network=offline name=Telegram elapsed_ms=297
linux: Wayland content 960x600 stride=3840 frame=1
source-window: frame_us=521910
linux: Wayland view presented 960x600 elapsed_ms=499
linux: Wayland first elapsed_ms=500 calls=70 timers=2 enosys=0 clients=1 protocol_errors=0 frames=1 releases=0 notices=0 last=none
desktop: native window opened wayland pid=2 mount_ms=502
linux: Wayland view updated after pointer input
"""


class DesktopLaunch(unittest.TestCase):
    def test_reject_preparation_packages_and_early_launch(self):
        API["session_start"](BOOT)
        for wrong in (BOOT + BOOT, BOOT.replace("true", "false"), "",
                      BOOT + "packages: read on demand bytes=1", BOOT + "desktop-reader:",
                      BOOT + "native: Linux", BOOT + "desktop: load telegram"):
            with self.assertRaises(ValueError):
                API["session_start"](wrong)

    def test_match_both_pids_exactly_once_with_real_reader_intervals(self):
        summarize = API["summarize"]
        result = summarize(TRACE, .30)
        self.assertEqual((result["reader_us"], result["system_read_us"], result["mount_ms"]),
                         (1300, 7900, 502))
        self.assertEqual(result["acquisition_to_frame_us"], 520910)
        self.assertEqual(result["acquisition_to_queue_us"] + result["queue_to_frame_us"], 520910)
        for old, new in (("begin_us=1000", "begin_us=1500"), ("begin_us=12700", "begin_us=7000"),
                         ("packages: acquisition bytes=279", "packages: acquisition bytes=278"),
                         ("sdk_pages=0", "sdk_pages=1"), ("network=offline", "network=online"),
                         ("name=Telegram", "name=Alternate"), ("frames=1", "frames=0"),
                         ("protocol_errors=0", "protocol_errors=1"), ("enosys=0", "enosys=3"),
                         ("after pointer input", "before input"), ("frame_us=521910", "frame_us=10"),
                         ("pid=1", "pid=3"), ("metadata=4041", "metadata=0"),
                         ("pid=2", "pid=1"), ("imports=32767", "imports=1"),
                         ("loaded_us=20500", "loaded_us=11900"), ("regions=3", "regions=4"),
                         ("Wayland first ", "Wayland running "), ("prefix=736", "prefix=64"),
                         ("time_us=22120", "time_us=0")):
            with self.subTest(old=old), self.assertRaises(ValueError):
                summarize(TRACE.replace(old, new), .3)
        for extra in [*API["STOP"], "desktop-source: reader=", "desktop-reader:", TRACE]:
            with self.assertRaises(ValueError):
                summarize(TRACE + extra, .3)
        for delta in [0, .01, 1.01, float("nan")]:
            with self.assertRaises(ValueError):
                summarize(TRACE, delta)

    def test_unexpected_input_never_reaches_the_disk_builder(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "input"
            source.write_bytes(b"abc")
            pin = (3, hashlib.sha256(b"abc").hexdigest())
            API["validate"](source, pin)
            link = source.with_name("link")
            link.symlink_to(source)
            with self.assertRaises(ValueError):
                API["validate"](link, pin)
            source.write_bytes(b"abd")
            with self.assertRaises(ValueError):
                API["validate"](source, pin)
            with self.assertRaises(ValueError):
                API["medium"](source.with_name("packages.img"), source, source)
            self.assertFalse(source.with_name("packages.img").exists())


if __name__ == "__main__":
    unittest.main()
