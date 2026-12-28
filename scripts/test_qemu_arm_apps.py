"""The APK GUI tests must prove a protected, metered AArch64 execution path."""
from contextlib import redirect_stderr, redirect_stdout
import io
import os
from pathlib import Path
import runpy
from struct import unpack_from
import sys
import unittest
from unittest.mock import Mock, patch
from zipfile import ZipFile

sys.path.insert(0, str(Path(__file__).resolve().parent))
try:
    apps = runpy.run_path(str(Path(__file__).with_name("qemu-arm-apps.py")))
    release = runpy.run_path(str(Path(__file__).with_name("qemu-apk-release.py")))
    steps = runpy.run_path(str(Path(__file__).with_name("qemu-apk-inherited.py")))
finally:
    sys.path.pop(0)


READY = "ARM64 APK EL0 ready SVC=ok kernel=private text=RX slots=RW-NX guard=ok"
EVENT = "ARM64 APK EL0 code=472 calls=3 steps=16"


def check(*lines):
    output = io.StringIO()
    with redirect_stdout(output):
        apps["check_native"]("\r\n".join(lines))
    return output.getvalue()


class ArmAppsTests(unittest.TestCase):
    def test_setup_and_multiple_events(self):
        self.assertIn("events=2", check("boot", READY, EVENT, "frame",
                                       "ARM64 APK EL0 code=4194304 calls=4096 steps=4096"))

    def test_launch_alone_or_failure_is_not_a_pass(self):
        for lines in ((READY,), (READY, EVENT), (EVENT, EVENT), (EVENT, READY, EVENT),
                      (READY, EVENT, READY, EVENT), (READY, EVENT, EVENT, "ARM64 APK EL0 unavailable"),
                      (READY.replace("RX", "RWX"), EVENT, EVENT)):
            with self.subTest(lines=lines), self.assertRaises(RuntimeError):
                check(*lines)

    def test_no_execution_before_open_and_compute_after_interaction(self):
        apps["check_native"](READY, review_only=True)
        with self.assertRaises(RuntimeError):
            apps["check_native"](READY + "\n" + EVENT, review_only=True)
        service = EVENT.replace("steps=16", "steps=3")
        with self.assertRaises(RuntimeError):
            check(READY, service, service)
        with redirect_stdout(io.StringIO()):
            apps["check_native"]("\n".join((READY, service, service)), require_compute=False)

    def test_invalid_span_or_accounting(self):
        for invalid in ("code=0", "code=17", "code=4194308", "calls=17", "calls=-1",
                        "calls=0", "calls=3 again", "steps=4097", "steps=00000"):
            key = invalid.split("=")[0]
            line = " ".join(invalid if part.startswith(key + "=") else part
                            for part in EVENT.split())
            with self.subTest(invalid=invalid), self.assertRaises(RuntimeError):
                check(READY, EVENT, line, EVENT)


def definitions(data):
    """Resolve the classes and superclasses declared in each DEX class_defs table."""
    def word(offset):
        return unpack_from("<I", data, offset)[0]

    def descriptor(index):
        string_index = word(word(0x44) + 4 * index)
        start = word(word(0x3c) + 4 * string_index)
        # All class descriptors in this fixture are short ASCII strings.
        length = data[start]
        return data[start + 1:start + 1 + length].decode("ascii")

    count, table = unpack_from("<II", data, 0x60)
    return [(descriptor(word(row)), descriptor(word(row + 8)))
            for row in range(table, table + count * 32, 32)]


class InheritedActivity(unittest.TestCase):
    def test_only_the_parent_definition_moves_to_classes2(self):
        child = "Ldev/orbita/inherited/StepActivity;"
        parent = "Ldev/orbita/inherited/BaseActivity;"
        base = (parent, "Landroid/app/Activity;")
        step = (child, parent)
        apk = steps["APK"]
        with ZipFile(apk) as single, ZipFile(apk.with_name("StepsMulti.apk")) as multi:
            for resource in ("AndroidManifest.xml", "resources.arsc"):
                self.assertEqual(single.read(resource), multi.read(resource))
            self.assertCountEqual([n for n in single.namelist() if n.endswith(".dex")], ["classes.dex"])
            self.assertCountEqual([n for n in multi.namelist() if n.endswith(".dex")],
                                  ["classes.dex", "classes2.dex"])
            self.assertCountEqual(definitions(single.read("classes.dex")), [step, base])
            self.assertEqual(definitions(multi.read("classes.dex")), [step])
            self.assertEqual(definitions(multi.read("classes2.dex")), [base])

    def test_multidex_selects_matching_disk_and_apk_on_both_cpus(self):
        for arm in (False, True):
            for multi in (False, True):
                argv = ["steps", "--out", "target/test"]
                if arm:
                    argv.append("--arm")
                if multi:
                    argv.append("--multidex")
                run = Mock()
                with self.subTest(arm=arm, multi=multi), patch.object(sys, "argv", argv), \
                        patch.dict(steps["release"], check=run):
                    steps["main"]()
                    run.assert_called_once()
                    (args, _, apk), options = run.call_args
                    self.assertEqual(args.arm, arm)
                    self.assertEqual(apk.name, "StepsMulti.apk" if multi else "Steps.apk")
                    self.assertEqual(options["source"], "/home/user/Загрузки/" + apk.name)
                    self.assertEqual(options["seed"], "seed-inherited-multidex" if multi else "seed-inherited")
                    self.assertEqual(options["name"], "inherited_multidex" if multi else "inherited")
                    self.assertEqual(options["runner"].keywords, dict(arm=arm, source=options["source"]))

    def events(self, arm, records, count=4):
        lines = [READY] if arm else ["UEFI entry reached", "android offloaded to AP worker"]
        for pid, (calls, cost) in enumerate(records, 1):
            if arm:
                lines.append(f"ARM64 APK EL0 code=1508 calls={calls} steps={cost}")
            else:
                lines.append(f"native: Android ring3 pid={pid} code=840 calls={calls}"
                             f" steps={cost} elapsed_ms=2")
        with redirect_stdout(io.StringIO()) as output:
            steps["check_steps"]("\r\n".join(lines), arm, count)
        return output.getvalue()

    def test_no_early_clicks_or_missing_parent_calls(self):
        good = [(4, 4), (35, 39), (8, 9), (8, 9)]
        for arm in (True, False):
            for count in (2, 3):
                with self.subTest(arm=arm, count=count):
                    self.assertEqual(self.events(arm, good[:count], count), "")
                    with self.assertRaises(RuntimeError):
                        self.events(arm, good[:count + 1], count)
            with self.assertRaises(RuntimeError):
                self.events(arm, [good[0], (34, 38), *good[2:]])
            result = self.events(arm, good)
            self.assertIn("code=1508" if arm else "code=840", result)
            if not arm:
                self.assertIn("events=4 services=55 compute=6 ms=8", result)

    def test_require_the_four_expected_events_on_either_cpu(self):
        for arm in (True, False):
            good = [(4, 4), (35, 39), (8, 9), (8, 9)]
            self.events(arm, good)
            for bad in (good[:3], good * 2, good[::-1], good[:2] + [(8, 8)] * 2,
                        good[:3] + [(9, 10)]):
                with self.subTest(arm=arm, bad=bad), self.assertRaises(RuntimeError):
                    self.events(arm, bad)

    def test_content_free_frames_can_never_prove_a_counter_change(self):
        for number in range(3):
            self.assertFalse(steps["counter"](bytes(480 * 1040 * 3), number))


class PhoneArguments(unittest.TestCase):
    def parse(self, *args):
        with patch.object(sys, "argv", ["camera", "--out", "target/test", *args]), \
                patch.dict(os.environ, {"QEMU_BIN": "pc", "QEMU_ARM_BIN": "arm"}):
            return release["parse"](release["phone_arguments"]("camera"))

    def test_guest_architecture(self):
        for flags, machine, cpus in (([], "pc", None), (["--arm"], "arm", 1),
                                     (["--arm", "--cpus", "4", "--qemu", "local"], "local", 4)):
            with self.subTest(flags=flags):
                args = self.parse(*flags)
                self.assertEqual((args.qemu, args.cpus), (machine, cpus))

    def test_bad_arguments(self):
        for flags in (["--cpus", "2"], ["--arm", "--cpus", "0"], ["--arm", "--ram", "0"],
                      ["--download"], ["--verify-only"]):
            with self.subTest(flags=flags), redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as exc:
                self.parse(*flags)
            self.assertEqual(exc.exception.code, 2)


if __name__ == "__main__":
    unittest.main()
