"""Check offline Measure, Blocks and PngInfo inputs, result bytes and evidence checks without a guest."""
from contextlib import redirect_stdout
import hashlib
import io
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import Mock, patch

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
try:
    measure = runpy.run_path(str(HERE / "qemu-apk-measure.py"))
finally:
    sys.path.pop(0)


def serial(arm, records):
    lines = ([measure["arm_fixture"].READY] if arm else
             ["UEFI entry reached", "android offloaded to AP worker"])
    for pid, (calls, steps) in enumerate(records, 17):
        cost = f"code=512 calls={calls} steps={steps}"
        lines.append("ARM64 APK EL0 " + cost if arm else
                     f"native: Android ring3 pid={pid} {cost} elapsed_ms=1")
    return "\n".join(lines)


class MeasureTests(unittest.TestCase):
    def test_regular_android_example_with_one_seed_and_no_download(self):
        for arm in (True, False):
            runner = Mock()
            argv = ["measure", "--out", "test"]
            if arm:
                argv.append("--arm")
            with patch.dict(measure["release"], check=runner), patch.object(sys, "argv", argv):
                measure["main"]()
            args, params = runner.call_args
            self.assertEqual(args[0].arm, arm)
            self.assertEqual(args[2], HERE.parent / "crates/orbita-apk/tests/measure/Measure.apk")
            self.assertEqual(params["seed"], "seed-android-measure")
            self.assertEqual(params["source"], "/home/user/Загрузки/Measure.apk")
            self.assertEqual(params["saved"], "/home/user/Android/dev.orbita.measure.apk")
            self.assertEqual(params["runner"].keywords, {"arm": arm})

    def test_png_info_has_a_distinct_apk_seed_and_native_event_sequence(self):
        for arm in (True, False):
            runner = Mock()
            argv = ["measure", "--png-info", "--out", "test"] + (["--arm"] if arm else [])
            with patch.dict(measure["release"], check=runner), patch.object(sys, "argv", argv):
                measure["main"]()
            args, params = runner.call_args
            self.assertEqual(args[0].arm, arm)
            self.assertEqual(args[2], HERE.parent / "crates/orbita-apk/tests/pnginfo/PngInfo.apk")
            self.assertEqual(params["seed"], "seed-android-png-info")
            self.assertEqual(params["source"], "/home/user/Загрузки/PngInfo.apk")
            self.assertEqual(params["saved"], "/home/user/Android/dev.orbita.pnginfo.apk")
            self.assertEqual(params["runner"].keywords, {"arm": arm, "png_info": True})
            events = measure["events"]
            records = measure["PNG_EVENTS"]
            with redirect_stdout(io.StringIO()):
                rows = events(serial(arm, records), arm, png_info=True)
                self.assertEqual([row[1:] for row in rows], list(records))
                for sequence in [measure["EVENTS"], measure["BLOCK_EVENTS"], records[:-1]]:
                    with self.assertRaises((RuntimeError, ValueError)):
                        events(serial(arm, sequence), arm, png_info=True)

    def test_png_info_matches_the_source_header_and_exact_saved_bytes(self):
        apk = measure["PNG_APK"].read_bytes()
        png = measure["INPUT"].read_bytes()
        raw = measure["record"](apk, len(png), png=png)
        head = b"ORBPREF\x02\x12dev.orbita.pnginfo" + hashlib.sha256(apk).digest()
        value = b"RGB\nDepth 8\nType 2\nNo alpha channel\n"
        self.assertEqual(raw, head + b"\x00\x01\x0cpng-info.txt\x01" +
                         len(value).to_bytes(2, "little") + value)
        header = bytearray(png[:33])
        header[24:26] = bytes([16, 4])
        self.assertEqual(measure["png_sample"](header), ("Grayscale", 16, 4, "Alpha channel"))
        for depth, kind in [(4, 2), (8, 5), (16, 3)]:
            header[24:26] = bytes([depth, kind])
            with self.assertRaises((RuntimeError, ValueError)):
                measure["png_sample"](header)
        with self.assertRaises((RuntimeError, ValueError)):
            measure["png_sample"](header[:20])

    def test_blocks_uses_its_own_apk_seed_and_event_sequence(self):
        for arm in (True, False):
            runner = Mock()
            argv = ["measure", "--blocks", "--out", "test"]
            if arm:
                argv.append("--arm")
            with patch.dict(measure["release"], check=runner), patch.object(sys, "argv", argv):
                measure["main"]()
            args, params = runner.call_args
            self.assertEqual(args[0].arm, arm)
            self.assertEqual(args[2], HERE.parent / "crates/orbita-apk/tests/blocks/Blocks.apk")
            self.assertEqual(params["seed"], "seed-android-blocks")
            self.assertEqual(params["source"], "/home/user/Загрузки/Blocks.apk")
            self.assertEqual(params["saved"], "/home/user/Android/dev.orbita.blocks.apk")
            self.assertEqual(params["runner"].keywords, {"arm": arm, "blocks": True})
            events = measure["events"]
            records = measure["BLOCK_EVENTS"]
            with redirect_stdout(io.StringIO()):
                rows = events(serial(arm, records), arm, blocks=True)
                self.assertEqual([row[1:] for row in rows], list(records))
                for sequence in [measure["EVENTS"], records[:-1], records[::-1]]:
                    with self.assertRaises((RuntimeError, ValueError)):
                        events(serial(arm, sequence), arm, blocks=True)
                with self.assertRaises((RuntimeError, ValueError)):
                    events(serial(arm, records), arm)

    def test_blocks_report_is_bound_to_the_package_and_both_units(self):
        apk = measure["BLOCKS_APK"].read_bytes()
        head = b"ORBPREF\x02\x11dev.orbita.blocks" + hashlib.sha256(apk).digest()
        for n, small, large in [(0, 0, 0), (4096, 1, 1), (4097, 2, 1), (65536, 16, 1),
                                (65537, 17, 2), (170438, 42, 3), (4 << 20, 1024, 64)]:
            value = f"{n} bytes\n4 KiB: {small}\n64 KiB: {large}\n".encode()
            raw = measure["record"](apk, n, blocks=True)
            self.assertEqual(raw, head + b"\x00\x01\x0ablocks.txt\x01" +
                             len(value).to_bytes(2, "little") + value)

    def test_private_record_binds_only_rounded_report_to_exact_apk(self):
        apk = measure["APK"].read_bytes()
        for count, ms in [(0, 0), (1, 1), (16, 1), (17, 2), (170438, 10653), (4 << 20, 262144)]:
            raw = measure["record"](apk, count)
            value = f"{count} bytes\n{ms} ms at 128 kb/s\n".encode()
            head = b"ORBPREF\x02\x12dev.orbita.measure" + hashlib.sha256(apk).digest()
            self.assertEqual(raw, head + b"\x00\x01\x08size.txt\x01" +
                             len(value).to_bytes(2, "little") + value)

    def test_evidence_rejects_missing_duplicated_or_wrong_event(self):
        records = measure["EVENTS"]
        for arm in (True, False):
            with redirect_stdout(io.StringIO()):
                events = measure["events"]
                self.assertEqual(len(events(serial(arm, records), arm)), len(records))
                for bad in (records[:-1], records + records[:1], records[::-1],
                            records[:5] + records[3:4] + records[-1:]):
                    with self.assertRaises((RuntimeError, ValueError)):
                        events(serial(arm, bad), arm)
                changing = serial(arm, records).replace("code=512", "code=508", 1)
                with self.assertRaises((RuntimeError, ValueError)):
                    events(changing, arm)


if __name__ == "__main__":
    unittest.main()
