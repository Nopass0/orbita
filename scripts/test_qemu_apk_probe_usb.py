"""Validate exact USB registration events independently of guest availability."""
from pathlib import Path
import runpy
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import check_android_native
import desktop_usb
import gui_fixture

API = runpy.run_path(str(Path(__file__).with_name("qemu-apk-probe-usb.py")))
APK = API["APK"]
CHECK = API["summarize"]


def transcript():
    native = (f"usb: protected BOT capacity={desktop_usb.CAPACITY} partition={desktop_usb.START} "
              f"sectors={desktop_usb.SECTORS} lun=0 fixed=true wp=true")
    rows = ["UEFI entry reached", native, API["PROJECTION"], "desktop-volume: programs=1 deferred=true"]
    code, calls, steps = APK["totals"](False, True)
    cases = [APK["REFUSED"], APK["ADDED"], "", "", APK["REMOVED"], APK["REFUSED"]]
    for i, (line, status) in enumerate(zip(cases, [1, 0, 3, 3, 0, 1], strict=True)):
        if line:
            rows.append(line)
        else:
            rows.append(f"{check_android_native.PREFIX} pid={100 + i} code={code} calls={calls} "
                        f"steps={steps} elapsed_ms=11")
            rows.append(APK["OPENED"])
            rows.extend(APK["MARKER"] + row for row in APK["expected"](False, True))
        rows.append(f"apk-usb: command status={status} elapsed_ns={i + 10}")
    return "\n".join(rows) + "\n"


def counters():
    samples = [(2 << 20, 64)]
    for size, calls in [(0, 0), (180 << 20, 20000), (84480, 2), (84480, 2), (0, 0), (0, 0)]:
        previous, count = samples[-1]
        samples.append((previous + size, count + calls))
    return samples


class UsbProbeGuestTests(unittest.TestCase):
    def test_two_opens_and_a_revoked_reference_are_reported_without_activity(self):
        result = CHECK(transcript(), counters())
        self.assertFalse(result["activity_started"])
        self.assertEqual(result["device_write_bytes"], 0)
        self.assertEqual(result["stop"], APK["FAILURE"])
        self.assertEqual([entry["step"] for entry in result["native_events"]], [2, 3])
        self.assertEqual(result["commands"][2], dict(command="first", elapsed_ns=12, status=3,
                                                       device_read_bytes=84480, device_read_operations=2))

    def test_no_weak_or_replaced_boot_or_foreign_process(self):
        text = transcript()
        for old, new in (("fixed=true", "fixed=false"), ("wp=true", "wp=false"),
                         (API["PROJECTION"], ""), ("UEFI entry reached", "UEFI entry reached\nUEFI entry reached"),
                         ("programs=1", "programs=2"), ("pid=102", "pid=0"), ("steps=", "jobs="),
                         ("status=3", "status=0"), ("elapsed_ns=12", "elapsed_ns=bad")):
            with self.subTest(old=old), self.assertRaises(ValueError):
                CHECK(text.replace(old, new, 1), counters())
        for bad in ("PANIC:", "ARM64 APK EL0 ", "native: Linux", APK["OPENED"], check_android_native.PREFIX):
            with self.assertRaises(ValueError):
                CHECK(text + bad, counters())

    def test_wrong_certificate_class_or_registration_sequence_is_rejected(self):
        text = transcript()
        for key in (APK["CERT"], APK["APK"][2], APK["ADDED"], APK["OPENED"], APK["REMOVED"], APK["REFUSED"],
                    APK["FAILURE"], "SDK_INT=0", "classes=32710", "method=697", "version=49279"):
            with self.subTest(key=key), self.assertRaises(ValueError):
                CHECK(text.replace(key, "tampered", 1), counters())
        native = next(row for row in text.splitlines() if check_android_native.PREFIX in row)
        for bad in (text.replace(native, "", 1), text.replace(native, native + "\n" + native, 1),
                    text.replace(native, "", 1).replace(APK["ADDED"], native + "\n" + APK["ADDED"], 1)):
            with self.assertRaises(ValueError):
                CHECK(bad, counters())

    def test_registration_reads_the_complete_file_and_only_opens_may_reread(self):
        for i in range(1, 7):
            samples = counters()
            size, calls = samples[i-1]
            samples[i] = (size, calls) if i in (2, 3, 4) else (size + 512, calls + 1)
            with self.subTest(step=i), self.assertRaises(ValueError):
                CHECK(transcript(), samples)
        for bad in (0, -1, 512.0, 513, 200 * 1024):
            samples = counters()
            samples[3] = (samples[2][0] + bad, samples[3][1])
            with self.assertRaises(ValueError):
                CHECK(transcript(), samples)
        with self.assertRaises(ValueError):
            CHECK(transcript(), counters()[:-1])

    def test_fixture_keeps_offline_single_usb_boot_and_refuses_any_writes(self):
        args = SimpleNamespace(efi="loader", apk="apk", program="client", system=None)
        with patch.object(gui_fixture, "run") as run, patch.dict(API["BUILDER"], build=lambda *a: {"ok": True}):
            API["launch"](args)
            self.assertEqual(run.call_args.kwargs, dict(network=False, cpus=1, memory_mib=3072, usb_boot=True))
            args.pkg("fresh")
            with self.assertRaises(ValueError):
                args.pkg("duplicate")
        bad = {"wr_bytes": 0, "wr_operations": 1, "rd_bytes": 4096, "rd_operations": 1}
        qmp = SimpleNamespace(call=lambda _: [dict(device="pkg", stats=bad)])
        with self.assertRaises(ValueError):
            API["MEDIA"]["media_stats"](qmp, operations=True)


if __name__ == "__main__":
    unittest.main()
