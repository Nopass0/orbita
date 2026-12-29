"""Check the trace parser without starting a guest or executing an APK."""
from pathlib import Path
import runpy
import sys
import tempfile
import unittest
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
try:
    probe = runpy.run_path(str(HERE / "qemu-apk-prologue.py"))
finally:
    sys.path.pop(0)


def trace(arm):
    if arm:
        boot = ["Orbita Phone ARM64 EL1", probe["arm_fixture"].READY]
        event = "ARM64 APK EL0 code=1748 calls=23 steps=28"
    else:
        boot = ["UEFI entry reached"]
        event = "native: Android ring3 pid=7 code=1269 calls=23 steps=28 elapsed_ms=6"
    return boot + ["APK prologue refused storage", event] + [
        "APK prologue " + line for line in probe["expected"](arm)
    ]


class Prologue(unittest.TestCase):
    def test_exact_events_and_no_entry_for_missing_file(self):
        validate = probe["validate"]
        for arm in (False, True):
            records = trace(arm)
            i = 2 + int(arm)
            self.assertIsNone(validate("\n".join(records[:i]), arm, negative=True))
            with self.assertRaises(RuntimeError):
                validate("\n".join(records), arm, negative=True)
            result = validate("\n".join(records), arm)
            self.assertEqual((result["calls"], result["steps"], result["stores"]), (23, 28, 8))
            self.assertEqual((result["methods"], result["completed"]), (6, 6))

    def test_stale_corrupted_reordered_or_duplicated_data_fails(self):
        validate = probe["validate"]
        for arm in (False, True):
            records = trace(arm)
            for i in range(len(records)):
                for altered in (records[:i] + records[i+1:], records[:i] + records[i:i+1] + records[i:]):
                    with self.assertRaises(RuntimeError):
                        validate("\n".join(altered), arm)
            log = "\n".join(records)
            for a, b in [("calls=23 steps=28", "calls=23 steps=27"),
                         ("Long(-1)", "Long(0)"), ("0xe032c", "0xe0368"),
                         ("implemented=false", "implemented=true"), (probe["CERT"], "0"*64),
                         (probe["APK"][2], "f"*64), ("getter=696", "getter=697")]:
                self.assertIn(a, log)
                with self.assertRaises(RuntimeError):
                    validate(log.replace(a, b, 1), arm)
            for suffix in ("PANIC:", "ARM64 fault", "disk error", "android offloaded to AP worker"):
                with self.assertRaises(RuntimeError):
                    validate(log + "\n" + suffix, arm)
            for i in range(1 + int(arm), len(records)-1):
                changed = records.copy()
                changed[i:i+2] = reversed(changed[i:i+2])
                with self.assertRaises(RuntimeError):
                    validate("\n".join(changed), arm)

    def test_attach_requires_a_partial_caller_and_real_stop(self):
        for arm in (False, True):
            prefix = trace(arm)[:2 + int(arm)]
            event = ("ARM64 APK EL0 code=5744 calls=68 steps=80" if arm else
                     "native: Android ring3 pid=7 code=4211 calls=68 steps=80 elapsed_ms=8")
            rows = ["APK prologue " + row for row in probe["expected"](arm, True)]
            log = "\n".join([*prefix, event, *rows])
            validate = probe["validate"]
            result = validate(log, arm, attach=True)
            self.assertEqual((result["methods"], result["completed"]), (10, 8))
            self.assertEqual((result["calls"], result["steps"]), (68, 80))
            self.assertEqual(result["stores"], 10)
            with self.assertRaises(RuntimeError):
                validate(log.replace("code=5744", "code=5492").replace("code=4211", "code=4032"),
                         arm, attach=True)
            with self.assertRaises(RuntimeError):
                validate(log, arm)
            for before, after in [("completed=8", "completed=9"), ("entered=10", "entered=9"),
                                  ("completed=8 ", ""), ("uid=1000", "uid=0"),
                                  ("present=false", "present=true"), ("version null", "version 2.1"),
                                  ("Set(size=0)", "Set(size=1)"), ("method=782", "method=779"),
                                  ("CAPABLE=Boolean(false)", "CAPABLE=Boolean(true)"),
                                  ("uncaught method=779", "method=779"),
                                  ("unit=139", "unit=101"), ("SDK_INT=0", "SDK_INT=4"),
                                  ("Min SDK version is 4.", "Min SDK version is 1."),
                                  ("0xe03c8", "0xe03c0"), (probe["ATTACH_END"], probe["END"]),
                                  ("calls=68", "calls=69"), ("steps=80", "steps=81")]:
                self.assertIn(before, log)
                with self.assertRaises(RuntimeError):
                    validate(log.replace(before, after, 1), arm, attach=True)

    def test_frozen_boot_rejects_early_reads_writes_and_incomplete_chain_scan(self):
        header = ["ARM64 frozen home stage=mounted sectors=512",
                  "ARM64 frozen tree entries=3 failed=0",
                  "ARM64 frozen home stage=restored sectors=512"]
        reads = ["ARM64 frozen home stage=before sectors=512",
                 "ARM64 frozen home stage=after sectors=512"]
        text = "\n".join(header + reads + reads[:1] + ["ARM64 frozen home stage=after sectors=380512"])
        self.assertEqual(probe["frozen_metrics"](text),
                         dict(boot_metadata_sectors=512, restore_sectors=0,
                              missing_file_sectors=0, probe_sectors=380000))
        for a, b in (("mounted sectors=512", "mounted sectors=511"),
                     ("restored sectors=512", "restored sectors=513"),
                     ("after sectors=512", "after sectors=799"),
                     ("380512", "1024"), ("failed=0", "failed=1"),
                     ("failed=0", "failed=0\nARM64 OrbitaFS batch=1"),
                     ("before", "after"), ("512", "-2")):
            with self.subTest(change=a), self.assertRaises(RuntimeError):
                probe["frozen_metrics"](text.replace(a, b))
        with self.assertRaises(RuntimeError):
            probe["frozen_metrics"](text + "\n" + text)

    def test_unverified_input_does_not_seed_a_guest(self):
        with tempfile.TemporaryDirectory() as name:
            src = Path(name) / "short.apk"
            src.write_bytes(b"PK")
            for arch in ([], ["--arm"]):
                argv = ["prologue", "--apk", str(src), "--out", name, *arch]
                with patch.object(sys, "argv", argv), patch.object(probe["subprocess"], "run") as run:
                    with self.assertRaises(RuntimeError):
                        probe["main"]()
                    run.assert_not_called()


if __name__ == "__main__":
    unittest.main()
