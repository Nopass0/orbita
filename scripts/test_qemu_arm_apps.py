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
                    self.assertEqual(options["saved"], steps["SAVED"])
                    self.assertEqual(options["runner"].keywords,
                                     dict(arm=arm, source=options["source"], application=False, base=False, launch=False))

    def test_steps_app_uses_a_public_abstract_parent_and_reads_the_application(self):
        child = "Ldev/orbita/stepsapp/PageActivity;"
        parent = "Ldev/orbita/reading/BaseActivity;"
        with ZipFile(steps["APP_APK"]) as apk:
            self.assertCountEqual([n for n in apk.namelist() if n.endswith(".dex")],
                                  ["classes.dex", "classes2.dex"])
            primary = apk.read("classes.dex")
            self.assertEqual(definitions(primary), [(child, parent)])
            data = apk.read("classes2.dex")
        self.assertEqual(definitions(data), [(parent, "Landroid/app/Activity;")])
        word = lambda at: unpack_from("<I", data, at)[0]
        class_def = word(0x64)
        self.assertEqual(word(class_def + 4), 0x401)
        cursor = word(class_def + 24)

        def leb():
            nonlocal cursor
            value = 0
            for shift in range(0, 35, 7):
                byte = data[cursor]
                cursor += 1
                value |= (byte & 127) << shift
                if byte < 128:
                    return value
            self.fail("invalid class data")

        self.assertEqual([leb() for _ in range(4)], [0, 2, 1, 1])
        # Two distinct protected fields precede the method declarations.
        self.assertEqual([(leb(), leb()), (leb(), leb())], [(0, 4), (1, 4)])
        _, constructor, _ = leb(), leb(), leb()
        _, on_create, code = leb(), leb(), leb()
        self.assertEqual((constructor, on_create), (0x10004, 4))
        words = unpack_from("<7H", data, code + 16)
        # invoke-super, invoke-virtual and move-result-object, in that order.
        self.assertEqual([words[i] & 255 for i in (0, 3, 6)], [0x6f, 0x6e, 0x0c])
        owner, proto, name = unpack_from("<HHI", data, word(0x5c) + 8 * words[4])
        result, params = unpack_from("<II", data, word(0x4c) + 12 * proto + 4)

        def string(index):
            offset = word(word(0x3c) + index * 4)
            return data[offset + 1:offset + 1 + data[offset]].decode("ascii")

        def descriptor(index):
            return string(word(word(0x44) + 4 * index))

        self.assertEqual((descriptor(owner), string(name), params, descriptor(result)),
                         ("Landroid/app/Activity;", "getApplication", 0, "Landroid/app/Application;"))
        self.assertNotIn(b"dev.orbita.stepsapp", data)

        def fields(dex):
            def u32(offset):
                return unpack_from("<I", dex, offset)[0]

            def text(index):
                offset = u32(u32(0x3c) + 4 * index)
                return dex[offset + 1:offset + 1 + dex[offset]].decode("ascii")

            def ty(index):
                return text(u32(u32(0x44) + 4 * index))

            rows = []
            for i in range(u32(0x50)):
                owner, kind, name = unpack_from("<HHI", dex, u32(0x54) + 8 * i)
                rows.append((ty(owner), text(name), ty(kind)))
            return rows

        # D8 names the defining class for super.pagesPerTap and the
        # subclass for unqualified progress. Both must share the base slots.
        view = "Landroid/widget/TextView;"
        self.assertEqual(fields(data), [(parent, "pagesPerTap", "I"), (parent, "progress", view)])
        self.assertEqual(fields(primary), [(parent, "pagesPerTap", "I"), (child, "pages", "I"),
                                           (child, "progress", view)])

    def test_steps_app_selects_its_own_disk_and_package_on_both_cpus(self):
        for arm in (False, True):
            argv = ["steps", "--out", "target/test", "--steps-app"]
            if arm:
                argv.append("--arm")
            run = Mock()
            with self.subTest(arm=arm), patch.object(sys, "argv", argv), \
                    patch.dict(steps["release"], check=run):
                steps["main"]()
                run.assert_called_once()
                (args, _, apk), options = run.call_args
                self.assertEqual(args.arm, arm)
                self.assertEqual(apk.name, "StepsApp.apk")
                self.assertEqual(options["source"], "/home/user/Загрузки/StepsApp.apk")
                self.assertEqual(options["saved"], "/home/user/Android/dev.orbita.stepsapp.apk")
                self.assertEqual(options["seed"], "seed-inherited-application")
                self.assertEqual(options["name"], "inherited_application")
                self.assertEqual(options["runner"].keywords,
                                 dict(arm=arm, source=options["source"], application=True, base=False, launch=False))

    def test_steps_base_checks_a_real_four_level_chain_across_two_files(self):
        leaf = "Ldev/orbita/stepsbase/PageActivity;"
        book = "Ldev/orbita/stepsbase/BookActivity;"
        section = "Ldev/orbita/reading/SectionActivity;"
        title = "Ldev/orbita/reading/TitleActivity;"
        with ZipFile(steps["BASE_APK"]) as apk:
            self.assertCountEqual([n for n in apk.namelist() if n.endswith(".dex")],
                                  ["classes.dex", "classes2.dex"])
            primary = definitions(apk.read("classes.dex"))
            self.assertIn((leaf, book), primary)
            self.assertIn((book, section), primary)
            self.assertCountEqual(definitions(apk.read("classes2.dex")),
                                  [(section, title), (title, "Landroid/app/Activity;")])
        for arm in (False, True):
            argv = ["steps", "--out", "target/test", "--steps-base"]
            if arm:
                argv.append("--arm")
            run = Mock()
            with self.subTest(arm=arm), patch.object(sys, "argv", argv), \
                    patch.dict(steps["release"], check=run):
                steps["main"]()
                run.assert_called_once()
                (args, _, apk), options = run.call_args
                self.assertEqual(args.arm, arm)
                self.assertEqual(apk.name, "StepsBase.apk")
                self.assertEqual(options["source"], "/home/user/Загрузки/StepsBase.apk")
                self.assertEqual(options["saved"], "/home/user/Android/dev.orbita.stepsbase.apk")
                self.assertEqual(options["seed"], "seed-inherited-base")
                self.assertEqual(options["name"], "inherited_base")
                self.assertEqual(options["runner"].keywords,
                                 dict(arm=arm, source=options["source"], application=False, base=True, launch=False))

    def test_steps_base_rejects_a_skipped_constructor_or_inherited_title(self):
        records = [(9, 10), (16, 18), (8, 9), (8, 9)]
        for arm in (False, True):
            for count in (2, 3, 4):
                output = self.events(arm, records[:count], count, base=True)
                if count == 4 and not arm:
                    self.assertIn("events=4 services=41 compute=5", output)
            for bad in [[(7, 8), *records[1:]], [records[0], (12, 14), *records[2:]],
                        [*records[:2], (7, 8), records[3]]]:
                with self.assertRaises(RuntimeError):
                    self.events(arm, bad, base=True)

    def test_application_callbacks_across_dex_files_use_the_launchbase_disk(self):
        leaf = "Ldev/orbita/launchbase/LaunchApplication;"
        reading = "Ldev/orbita/launchbase/ReadingApplication;"
        session = "Ldev/orbita/bootstrap/SessionApplication;"
        journal = "Ldev/orbita/bootstrap/JournalApplication;"
        with ZipFile(steps["LAUNCH_APK"]) as apk:
            self.assertCountEqual([n for n in apk.namelist() if n.endswith(".dex")],
                                  ["classes.dex", "classes2.dex"])
            primary = definitions(apk.read("classes.dex"))
            self.assertIn((leaf, reading), primary)
            self.assertIn((reading, session), primary)
            self.assertCountEqual(definitions(apk.read("classes2.dex")),
                                  [(session, journal), (journal, "Landroid/app/Application;")])
        for arm in (False, True):
            argv = ["steps", "--out", "target/test", "--launch-base"]
            if arm:
                argv.append("--arm")
            run = Mock()
            with self.subTest(arm=arm), patch.object(sys, "argv", argv), \
                    patch.dict(steps["release"], check=run):
                steps["main"]()
                run.assert_called_once()
                (args, _, apk), options = run.call_args
                self.assertEqual(args.arm, arm)
                self.assertEqual(apk.name, "LaunchBase.apk")
                self.assertEqual(options["source"], "/home/user/Загрузки/LaunchBase.apk")
                self.assertEqual(options["saved"], "/home/user/Android/dev.orbita.launchbase.apk")
                self.assertEqual(options["seed"], "seed-android-launchbase")
                self.assertEqual(options["name"], "android_launchbase")
                self.assertEqual(options["runner"].keywords,
                                 dict(arm=arm, source=options["source"], application=False,
                                      base=False, launch=True))

    def test_application_must_attach_then_create_before_first_activity(self):
        records = [(72, 84), (2, 2), (27, 34), (8, 9), (8, 9)]
        for arm in (False, True):
            for count in (3, 4, 5):
                self.events(arm, records[:count], count, launch=True)
            for bad in (records[1:], [(43, 50), *records[1:]], [(37, 42), *records[1:]],
                        [(8, 8), (29, 34), (35, 42), *records[1:]],
                        [records[0], records[2], records[1], *records[3:]],
                        records[:1] + records, records[:-1]):
                with self.assertRaises(RuntimeError):
                    self.events(arm, bad, launch=True)

    def test_count_helpers_run_once_before_activity_and_the_only_reset(self):
        records = [(34, 37), (2, 2), (22, 26), (13, 14)]
        for arm in (False, True):
            self.events(arm, records[:3], 3, launch_count=True)
            self.events(arm, records, launch_count=True)
            for bad in (records[1:], [(10, 10), *records[1:]],
                        [(2, 2), (15, 16), (17, 19), *records[1:]],
                        [*records, records[3]], records[:-1]):
                with self.assertRaises(RuntimeError):
                    self.events(arm, bad, launch_count=True)

    def test_count_resets_to_zero_after_open_and_checks_both_files(self):
        source, saved = "/home/user/Загрузки/LaunchCount.apk", steps["COUNT_SAVED"]
        apk = steps["COUNT_APK"].read_bytes()
        for arm in (False, True):
            phone = Mock()
            taps, frames = [], []
            phone.log.read_text.return_value = (READY if arm else
                                                "UEFI entry reached\nandroid offloaded to AP worker")

            def read(path):
                self.assertIn(path, (source, saved))
                return apk if path == source or taps else None

            def frame(name, ready):
                if name == "reset":
                    self.assertFalse(ready("one"))
                self.assertTrue(ready(name))
                frames.append(name)
                return name

            def matches(name, number, *, application, reset):
                self.assertTrue(application and reset)
                return {"one": 1, "reset": 0}[name] == number

            def fraction(_, __, area, *args):
                return 1 if area == steps["SHEET"] else 0

            checks = Mock()
            phone.frame.side_effect = frame
            run = steps["exercise"]
            with patch.dict(steps["android"], review=lambda *_: "review"), patch.dict(
                    run.__globals__, fraction=fraction, counter=matches, check_steps=checks,
                    tap=lambda _, x, y, n: taps.append((x, y, n))):
                run(phone, read, lambda: None, apk, arm=arm, source=source, launch_count=True)
            self.assertEqual(taps, [(340, 944, 2), (340, 944, 2), (367, 582, 2)])
            self.assertEqual(frames, ["installed", "one", "reset"])
            self.assertEqual([c.args[2] for c in checks.call_args_list], [3, 4])
            self.assertTrue(all(c.kwargs["launch_count"] for c in checks.call_args_list))

    def test_count_helpers_use_the_ledger_dex_and_a_fresh_disk(self):
        with ZipFile(steps["COUNT_APK"]) as apk:
            self.assertIn(("Ldev/orbita/launchcount/CountApplication;", "Landroid/app/Application;"),
                          definitions(apk.read("classes.dex")))
            self.assertEqual(list(definitions(apk.read("classes2.dex"))),
                             [("Ldev/orbita/launchcount/Ledger;", "Ljava/lang/Object;")])
        for arm in (False, True):
            argv = ["steps", "--launch-count", "--out", "target/test"]
            if arm:
                argv.append("--arm")
            run = Mock()
            with patch.object(sys, "argv", argv), patch.dict(steps["release"], check=run):
                steps["main"]()
                run.assert_called_once()
                (args, _, apk), options = run.call_args
                self.assertEqual(args.arm, arm)
                self.assertEqual(apk.name, "LaunchCount.apk")
                self.assertEqual(options["source"], "/home/user/Загрузки/LaunchCount.apk")
                self.assertEqual(options["saved"], "/home/user/Android/dev.orbita.launchcount.apk")
                self.assertEqual(options["seed"], "seed-android-launchcount")
                self.assertEqual(options["name"], "android_launchcount")
                self.assertEqual(options["runner"].keywords,
                                 dict(arm=arm, source=options["source"], launch_count=True))
            for extra in ["--launch-base", "--multidex", "--steps-app", "--steps-base"]:
                with patch.object(sys, "argv", argv + [extra]), redirect_stderr(io.StringIO()):
                    with self.assertRaises(SystemExit):
                        steps["main"]()

    def events(self, arm, records, count=None, *, application=False, base=False, launch=False,
               launch_count=False):
        lines = [READY] if arm else ["UEFI entry reached", "android offloaded to AP worker"]
        for pid, (calls, cost) in enumerate(records, 1):
            if arm:
                lines.append(f"ARM64 APK EL0 code=1508 calls={calls} steps={cost}")
            else:
                lines.append(f"native: Android ring3 pid={pid} code=840 calls={calls}"
                             f" steps={cost} elapsed_ms=2")
        with redirect_stdout(io.StringIO()) as output:
            steps["check_steps"]("\r\n".join(lines), arm, count, application=application,
                                 base=base, launch=launch, launch_count=launch_count)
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

    def test_steps_app_rejects_a_skipped_identity_check_or_an_old_trace(self):
        records = [(5, 6), (42, 50), (9, 10), (9, 10)]
        for arm in (False, True):
            for count in (2, 3, 4):
                output = self.events(arm, records[:count], count, application=True)
                if count == 4 and not arm:
                    self.assertIn("events=4 services=65 compute=11", output)
            for wrong in [(35, 39), (42, 49), (41, 50)]:
                with self.subTest(arm=arm, wrong=wrong), self.assertRaises(RuntimeError):
                    self.events(arm, [records[0], wrong, *records[2:]], application=True)
            for old in [[(4, 4), *records[1:]], [*records[:2], (8, 9), records[3]]]:
                with self.assertRaises(RuntimeError):
                    self.events(arm, old, application=True)
            with self.assertRaises(RuntimeError):
                self.events(arm, records)

    def test_application_requires_a_title_longer_than_the_fallback_or_old_title(self):
        # Keep the numeral and child controls identical in both cases.
        contrast = steps["counter"].__globals__
        def pixels(frame, area, delta):
            if area == steps["DIGIT"]:
                return 317
            if area == (210, 525, 270, 529):
                return 0
            if area == steps["APP_TITLE"]:
                return frame
            return 1000

        with patch.dict(contrast, contrast=pixels):
            self.assertTrue(steps["counter"](1000, 0))
            self.assertFalse(steps["counter"](1000, 0, application=True))
            self.assertTrue(steps["counter"](1200, 0, application=True))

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
