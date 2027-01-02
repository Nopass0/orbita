"""Check the trace parser without starting a guest or executing an APK."""
from io import StringIO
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
            event = ("ARM64 APK EL0 code=8932 calls=68 steps=80" if arm else
                     "native: Android ring3 pid=7 code=6561 calls=68 steps=80 elapsed_ms=8")
            rows = ["APK prologue " + row for row in probe["expected"](arm, True)]
            log = "\n".join([*prefix, event, *rows])
            validate = probe["validate"]
            result = validate(log, arm, attach=True)
            self.assertEqual((result["methods"], result["completed"]), (10, 8))
            self.assertEqual((result["calls"], result["steps"]), (68, 80))
            self.assertEqual(result["stores"], 10)
            current = 8932 if arm else 6561
            for old in ((5744, 5492) if arm else (4211, 4032)):
                with self.assertRaises(RuntimeError):
                    validate(log.replace(f"code={current}", f"code={old}"), arm, attach=True)
            for unentered in (772, 777):
                with self.assertRaises(RuntimeError):
                    validate(log.replace("method=779 ", f"method={unentered} ", 1), arm, attach=True)
            with self.assertRaises(RuntimeError):
                validate(log, arm)
            for before, after in [("completed=8", "completed=9"), ("entered=10", "entered=9"),
                                  ("completed=8 ", ""), ("uid=1000", "uid=0"),
                                  ("primary-code-only", "primary-dex-only"),
                                  ("files=6", "files=5"), ("classes=32710", "classes=32709"),
                                  ("application=1/2179", "application=2/2179"),
                                  ("application=1/2179", "application=1/2178"),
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

    @staticmethod
    def registered_trace(reads=(0, 572500, 169, 169, 0, 0)):
        sectors = 1121
        lines = ["Orbita Phone ARM64 EL1", probe["arm_fixture"].READY,
                 f"ARM64 frozen home stage=mounted sectors={sectors}",
                 "ARM64 frozen tree entries=3 failed=0",
                 f"ARM64 frozen home stage=restored sectors={sectors}"]
        code, calls, steps = probe["totals"](True, True)
        opened = [probe["OPENED"]] + ["APK prologue " + row for row in probe["expected"](True, True)]
        reports = [[probe["REFUSED"]], [probe["ADDED"]], opened, opened,
                   [probe["REMOVED"]], [probe["REFUSED"]]]
        for index, (amount, report) in enumerate(zip(reads, reports, strict=True)):
            lines.append(f"ARM64 frozen home stage=before sectors={sectors}")
            if index in (2, 3):
                lines.append(f"ARM64 APK EL0 code={code} calls={calls} steps={steps}")
            sectors += amount
            lines.append(f"ARM64 frozen home stage=after sectors={sectors}")
            lines.extend(report)
        return lines

    def test_registration_needs_both_real_el0_entries_and_unregistered_controls(self):
        validate = probe["registration_metrics"]
        lines = self.registered_trace()
        result = validate("\n".join(lines))
        self.assertEqual(result["registration_sectors"], 572500)
        self.assertEqual(result["open_sectors"], [169, 169])
        self.assertEqual(result["missing_sectors"], [0, 0])
        self.assertEqual(result["native_events"], 2)
        self.assertEqual(result["stop"], probe["FAILURE"])
        self.assertIs(result["activity_started"], False)
        for i, line in enumerate(lines):
            for extra in ([], [line, line]):
                with self.subTest(line=line), self.assertRaises(RuntimeError):
                    validate("\n".join(lines[:i] + extra + lines[i+1:]))

    def test_registration_rejects_incompatible_source_reuse_and_stale_telemetry(self):
        validate = probe["registration_metrics"]
        text = "\n".join(self.registered_trace())
        for a, b in ((probe["CERT"], "0"*64), (probe["APK"][2], "0"*64),
                     ("dex=6", "dex=4"), ("version=49279", "version=1"),
                     ("reused=true", "reused=false"), ("uid=1000", "uid=1002"),
                     ("calls=68", "calls=64"), ("SDK_INT=0", "SDK_INT=19"),
                     ("failed=0", "failed=0\nARM64 OrbitaFS batch=1"),
                     ("restored sectors=1121", "restored sectors=1122"),
                     ("before sectors=1121", "before sectors=1122"),
                     ("after sectors=1121", "after sectors=1120")):
            self.assertIn(a, text)
            with self.subTest(change=a), self.assertRaises(RuntimeError):
                validate(text.replace(a, b, 1))
        for pos, value in [(0, 1), (1, 1), (2, 0), (2, 572500), (3, 0), (4, 1), (5, 1)]:
            reads = [0, 572500, 169, 169, 0, 0]
            reads[pos] = value
            with self.subTest(pos=pos, value=value), self.assertRaises(RuntimeError):
                validate("\n".join(self.registered_trace(reads)))

    def test_registration_cannot_fall_back_to_a_writable_or_x86_disk(self):
        for options in ([], ["--arm"], ["--frozen-home"], ["--arm", "--frozen-home", "--review"]):
            argv = ["prologue", "--register", "--download", "--out", "unused", *options]
            with patch.object(sys, "argv", argv), patch("sys.stderr", new=StringIO()), \
                    patch.object(probe["subprocess"], "run") as run, self.assertRaises(SystemExit) as error:
                probe["main"]()
            self.assertEqual(error.exception.code, 2)
            run.assert_not_called()

    def test_foss_review_rejects_wrong_file_content_and_code_execution(self):
        review = probe["apk_foss_review"]
        sha = probe["APK"][2]
        info = ("\n".join(review.HEADER) + "\nActivity org.telegram.ui.LaunchActivity").encode()
        for arm in (False, True):
            clean = "\n".join(trace(arm)[:2 if arm else 1])
            event = next(row for row in trace(arm) if " calls=" in row)

            def validate(data, meta, log):
                return review.validate(data, meta, sha, log, arm)

            for suffix in (b"", b"\n"):
                validate(sha.encode() + suffix, info, clean)
            for wrong in (sha[:-1], sha + " ", sha + "\n\n", " " + sha, probe["CERT"]):
                with self.assertRaises(RuntimeError):
                    validate(wrong.encode(), info, clean)
            for before, after in ((b"49279", b"49280"), (b"no permissions", b"permissions"),
                                  (b"dex 6", b"dex 1"), (b"metadata only", b"installed"),
                                  (b"org.telegram.messenger.beta", b"other"),
                                  (b"LaunchActivity", b"OtherActivity")):
                with self.assertRaises(RuntimeError):
                    validate(sha.encode(), info.replace(before, after), clean)
            for changed in (clean + "\n" + clean, clean + "\nAPK prologue refused storage",
                            clean + "\n" + event):
                with self.assertRaises((ValueError, RuntimeError)):
                    validate(sha.encode(), info, changed)

    def test_foss_review_requires_two_certificate_and_two_file_rows(self):
        visible = probe["apk_foss_review"].visible
        contrast = probe["android"]["contrast"]
        self.assertFalse(visible(b"", contrast))
        frame = bytearray(480 * 1040 * 3)

        def mark(center, value):
            for y in range(center - 5, center + 5):
                for left, right in ((130, 192), (211, 252), (407, 423)):
                    start = (480 * y + left) * 3
                    frame[start:start + (right - left) * 3] = bytes([value]) * (right - left) * 3

        for y in (151, 176, 240, 873, 945):
            mark(y, 238)
        self.assertTrue(visible(frame, contrast))
        self.assertFalse(visible(frame, contrast, complete=True))
        # Blank each row or the copy icon while the others remain visible.
        detail = (312, 348, 384, 420, 456, 492, 894)
        for y in detail:
            mark(y, 238)
        self.assertTrue(visible(frame, contrast, complete=True))
        for y in detail:
            mark(y, 0)
            self.assertFalse(visible(frame, contrast, complete=True))
            mark(y, 238)

    def test_review_conflicts_are_rejected_before_boot_or_download(self):
        for extra, expected in ((["--attach"], "--review"), (["--arm", "--frozen-home"], "writable")):
            with patch.object(sys, "argv", ["prologue", "--out", "unused", "--review", *extra, "--download"]), \
                    patch.object(sys, "stderr", new_callable=StringIO) as err, \
                    patch.object(probe["subprocess"], "run") as run:
                with self.assertRaises(SystemExit) as outcome:
                    probe["main"]()
                self.assertEqual(outcome.exception.code, 2)
                self.assertIn(expected, err.getvalue().strip().splitlines()[-1])
                run.assert_not_called()

    def test_review_rejects_empty_or_incorrect_pixels(self):
        for frame in (b"", bytes(480 * 1040 * 3)):
            self.assertFalse(probe["apk_foss_review"].verified_rows(frame))
            with self.assertRaises(RuntimeError):
                probe["apk_foss_review"].check_rows(frame)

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

    def test_stream_two_distinct_processes_and_strict_stop_before_activity(self):
        stream = probe["apk_foss_stream"]
        for arm in (False, True):
            code, calls, steps = totals = stream.installed_totals(arm)
            self.assertEqual(totals, (118652 if arm else 90021, 3467, 5411))
            boot = trace(arm)[:1 + int(arm)]
            records = boot + ["APK stream Install elapsed_ms=Some(100) result=Ok(None)"]
            for pid in (7, 8):
                native = (f"ARM64 APK EL0 code={code} calls={calls} steps={steps}" if arm else
                          f"native: Android ring3 pid={pid} code={code} calls={calls} steps={steps} elapsed_ms=1")
                records.extend((native, "APK stream Open elapsed_ms=Some(3) result=" + stream.ENTERED))
            records.append("APK stream Remove elapsed_ms=Some(0) result=Ok(None)")
            text = "\n".join(records)
            for n, end in enumerate((0, 1, 3, 5, 6)):
                part = "\n".join(records[:len(boot) + end])
                self.assertEqual(stream.trace(part, arm, totals, n), [100, 3, 3, 0][:n])
            with self.assertRaises(RuntimeError) as failure:
                stream.trace(text.replace(f"code={code}", "code=7"), arm, totals, 4)
            self.assertEqual(str(failure.exception),
                             f"APK code bytes, calls, steps: observed {(7, calls, steps)}, expected {totals}")
            with self.assertRaisesRegex(RuntimeError, "^malformed (EL0|ring 3) event$"):
                stream.trace(text.replace("code=", "code=private"), arm, totals, 4)
            for k in range(len(records)):
                for changed in (records[:k] + records[k+1:], records[:k] + [records[k]] + records[k:]):
                    with self.assertRaises(RuntimeError):
                        stream.trace("\n".join(changed), arm, totals, 4)
            for old, new in (("Install", "Remove"), ("Some(3)", "None"), ("providers: 4", "providers: 1"),
                             ("pending: 12856", "pending: 9492"), ("method: 9446", "method: 9447"),
                             (stream.ENTERED, "Ok(Some(ProvidersComplete { count: 4 }))"),
                             (stream.ENTERED, "Ok(Some(Created))"), (stream.ENTERED, "Ok(Some(Attached))"),
                             ("calls=3467 steps=5411", "calls=88 steps=113"), ("calls=", "lost="),
                             (stream.ENTERED, 'Ok(Some(Exception { method: 779, unit: 139, message: "SDK 0" }))')):
                with self.assertRaises(RuntimeError):
                    stream.trace(text.replace(old, new), arm, totals, 4)
            with self.assertRaises(RuntimeError):
                stream.trace(text + "\nAPK prologue refused", arm, totals, 4)
            if not arm:
                with self.assertRaises(RuntimeError):
                    stream.trace(text.replace("pid=8", "pid=7"), arm, totals, 4)

    def test_release_card_cannot_use_probe_lines_faults_or_a_second_boot(self):
        stream = probe["apk_foss_stream"]
        for arm in (False, True):
            totals = stream.installed_totals(arm)
            text = "\n".join(trace(arm)[:1 + int(arm)])
            event = "ARM64 APK EL0 code={} calls={} steps={}".format(*totals)
            stream.retail.boot(text, arm, totals, 0)
            for bad in ("PANIC:", "APK stream Install", "APK input linked ", "APK prologue ",
                        "native: Android ring3", "ARM64 fault", text, event):
                with self.assertRaises(RuntimeError):
                    stream.retail.boot(text + "\n" + bad, arm, totals, 0)
            if arm:
                with self.assertRaises(RuntimeError):
                    stream.retail.boot(text, arm, totals, 1)
                text += ("\n" + event)*2
                with self.assertRaises(RuntimeError):
                    stream.retail.boot(text, arm, (123, 4, 5), 2)
            stream.retail.boot(text, arm, totals, 2)

    def test_release_timings_require_four_observations_and_never_invent_process_counts(self):
        retail = probe["apk_foss_stream"].retail
        for arm in (False, True):
            item = retail.Observations(arm, (123, 4, 5))
            with self.assertRaises(RuntimeError):
                item.report(probe["APK"], probe["CERT"], 140)
            item.samples.extend([50, 48, 17, 21])
            r = item.report(probe["APK"], probe["CERT"], 140)
            self.assertEqual("el0" in r, arm)
            self.assertEqual(r["completed_label"], retail.COMPLETE)
            self.assertEqual(r["stopped_label"], retail.STOPPED)
            self.assertEqual(r["entered_label"], retail.ENTERED)
            self.assertEqual(r["application_callback"], [1, 9446])
            self.assertIs(r["application_on_create_entered"], True)
            self.assertIs(r["application_on_create_returned"], False)
            self.assertEqual((r["initialized_providers"], r["pending_providers"]), (4, 0))
            self.assertIs(r["application_on_create"], False)
            self.assertIs(r["activity"], False)
            self.assertNotIn("guest_open_ms", r)
            self.assertNotIn("calls", r)
            self.assertEqual(r["host_tap_to_frame_ns"]["open"], [48, 17])

    def test_release_status_matches_only_complete_pixels_in_the_card(self):
        retail = probe["apk_foss_stream"].retail
        from hashlib import sha256
        black = sha256(bytes((234 - 26)*(287 - 225)*3)).hexdigest()
        frame = bytearray(480*1040*3)
        self.assertFalse(retail.completed(frame))
        header = sha256(bytes((268 - 26)*(287 - 225)*3)).hexdigest()
        bottom = sha256(bytes((250 - 24)*(908 - 860)*3)).hexdigest()
        callback = sha256(bytes((219 - 26)*(328 - 298)*3)).hexdigest()
        with (patch.object(retail, "COMPLETE", header), patch.object(retail, "STOPPED", bottom),
              patch.object(retail, "ENTERED", callback)):
            self.assertTrue(retail.completed(frame))
            for x, y in [(267, 286), (218, 327), (249, 907)]:
                sample = bytearray(frame)
                sample[3*(480*y + x)] = 1
                self.assertFalse(retail.completed(sample))
        self.assertFalse(retail.matches(frame[:-1], black))
        frame[33] = 234
        self.assertTrue(retail.matches(frame, black))
        frame[3*(480*286 + 233)] = 1
        self.assertFalse(retail.matches(frame, black))

    def test_release_mode_cannot_suppress_requested_measurements(self):
        for flags in ([], ["--review"], ["--stream-launch", "--check-input"],
                      ["--stream-launch", "--check-scan"], ["--stream-launch", "--verify-only"],
                      ["--stream-launch", "--cpus", "4", "--check-parallel-hashes"]):
            argv = ["prologue", "--out", "unused", "--release-card", "--apk", "unused.apk", *flags]
            with (patch.object(sys, "argv", argv), patch.object(sys, "stderr", new_callable=StringIO),
                  patch.dict(probe["main"].__globals__, {"check": lambda *_: self.fail()})):
                with self.assertRaises(SystemExit):
                    probe["main"]()

    def test_stream_owner_and_source_bind_the_full_receipt(self):
        stream = probe["apk_foss_stream"]
        data = stream.receipt(probe["APK"], probe["CERT"], probe["PACKAGE"])
        self.assertTrue(data.startswith(b"ORBREF\2\xe8\x03\0\0org.telegram.messenger.beta\0"))
        self.assertTrue(data.endswith(b"/home/user/probe.apk"))
        self.assertIn(bytes.fromhex(probe["CERT"]) + bytes.fromhex(probe["APK"][2]), data)
        self.assertEqual(len(data), 140)

    def test_review_back_never_touches_install_and_requires_split_controls_to_launch(self):
        review = probe["apk_foss_review"]
        self.assertEqual(review.BACK, (78, 944))
        contrast = probe["android"]["contrast"]
        frame = bytearray(480 * 1040 * 3)

        def mark(left, right, y):
            for row in range(y - 7, y + 7):
                offset = (480 * row + left) * 3
                frame[offset:offset + (right - left)*3] = b"\xff" * ((right - left) * 3)

        for y in (151, 176, 240, 873, 945):
            mark(150, 192, y)
            mark(215, 252, y)
        self.assertTrue(review.visible(frame, contrast))
        self.assertFalse(review.visible(frame, contrast, split=True))
        mark(59, 101, 945)
        self.assertFalse(review.visible(frame, contrast, split=True))
        mark(316, 372, 945)
        self.assertTrue(review.visible(frame, contrast, split=True))

    def test_stream_reopen_requires_the_same_label_across_hover_states(self):
        same = probe["apk_foss_stream"].same_open_button
        blank = bytearray(480 * 1040 * 3)

        def button(red, offset):
            frame = blank.copy()
            for y in range(927, 960):
                for x in range(244, 445):
                    n = 3 * (480 * y + x)
                    frame[n:n+3] = (255, 255, 255) if offset <= x < offset + 4 else (red, 90, 231)
            return frame

        action = button(38, 315)
        self.assertTrue(same(action, button(56, 315)))
        self.assertFalse(same(action, button(56, 318)))
        self.assertFalse(same(action, blank))
        self.assertFalse(same(blank, blank))
        self.assertFalse(same(action, action[:-1]))

    def test_stream_x86_cpu_count_is_explicit_and_limited_to_that_mode(self):
        parser = probe["release"]["arguments"]("test")
        parser.add_argument("--stream-launch", action="store_true")
        argv = ["prologue", "--out", "unused", "--cpus", "3"]
        with patch.object(sys, "argv", [*argv, "--stream-launch"]):
            self.assertEqual(probe["release"]["parse"](parser).cpus, 3)
        with patch.object(sys, "argv", argv), patch.object(sys, "stderr", new_callable=StringIO):
            with self.assertRaises(SystemExit):
                probe["release"]["parse"](parser)

    def test_stream_scan_requires_real_progress_only_on_a_non_presenting_worker(self):
        scan = probe["apk_foss_stream"].scan_report
        size = probe["APK"][1]
        begin = "APK v2 start ms=Some(20) workers=2"
        run = "APK v2 scan worker=1 page=65536 turns=1923"
        finish = f"APK v2 finish ms=Some(152) size={size} accepted=true"
        text = "\n".join((begin, run, finish, "APK stream Install"))
        expected = {"elapsed_ms": 132, "online_workers": 2, "scan_workers": [1],
                    "worker_turns": 1923, "page_bytes": 65536}
        self.assertEqual(scan(text, arm=False, cpus=3, size=size, strict=True), expected)
        two = begin.replace("workers=2", "workers=1") + "\n" + finish
        self.assertEqual(scan(two, arm=False, cpus=2, size=size, strict=True)["scan_workers"], [])
        self.assertIsNone(scan("", arm=False, cpus=2, size=size))
        for wrong in ("", two, begin + "\n" + finish):
            with self.assertRaises(RuntimeError):
                scan(wrong, arm=False, cpus=3, size=size, strict=True)
        with self.assertRaises(RuntimeError):
            scan(text, arm=True, cpus=3, size=size)
        with self.assertRaises(RuntimeError):
            scan(text, arm=False, cpus=2, size=size)
        for old, new in ((begin, ""), (finish, ""), (run, run + "\n" + run),
                         ("worker=1", "worker=0"), ("worker=1", "worker=2"),
                         ("page=65536", "page=0"), ("turns=1923", "turns=0"),
                         ("Some(152)", "Some(19)"), ("Some(20)", "None"),
                         ("accepted=true", "accepted=false"), (str(size), "13"),
                         ("APK stream Install", "APK stream Install\n" + begin)):
            with self.assertRaises(RuntimeError):
                scan(text.replace(old, new), arm=False, cpus=3, size=size)

    def test_stream_helper_admission_must_agree_with_both_actual_results(self):
        scan = probe["apk_foss_stream"].scan_report
        paired = probe["apk_foss_stream"].require_parallel_hashes
        size = probe["APK"][1]
        begin = "APK v2 start ms=Some(20) workers=3"
        offer = "APK split primary=2 status="
        content = "APK v2 scan worker=2 page=65536 turns=1926"
        digest = "APK v2 digest worker=1 page=65536 turns=1923"
        finish = f"APK v2 finish ms=Some(152) size={size} accepted=true"

        def check(*lines):
            return scan("\n".join((begin, *lines, finish)), arm=False, cpus=4, size=size, strict=True)

        for answer in ("idle", "queued"):
            result = check(offer + answer, content, digest)
            self.assertEqual(result["helper_admission"], [answer])
            paired(result, size)
        for answer in ("full", "source", "occupied"):
            result = check(offer + answer, content)
            self.assertEqual(result["helper_admission"], [answer])
            with self.assertRaises(RuntimeError):
                paired(result, size)
            with self.assertRaises(RuntimeError):
                check(offer + answer, content, digest)
        partial = digest.replace("1923", "3")
        tail = content.replace("1926", "1920")
        delayed = offer + "queued"
        resumed = check(delayed, content, partial, offer + "source", tail)
        self.assertEqual(resumed["helper_admission"], ["queued", "source"])
        with self.assertRaises(RuntimeError):
            paired(resumed, size)
        for rows in ((delayed, content), (delayed, delayed, content, digest),
                     (delayed.replace("=2", "=1"), content, digest),
                     (offer + "invalid", content), (offer + "single", content),
                     (content, delayed, digest), (content, digest, delayed),
                     (delayed, content, partial, tail)):
            with self.assertRaises(RuntimeError):
                check(*rows)

    def test_stream_digest_uses_the_spare_worker_and_keeps_both_resume_positions(self):
        scan = probe["apk_foss_stream"].scan_report
        size = probe["APK"][1]
        begin = "APK v2 start ms=Some(20) workers=3"
        content = "APK v2 scan worker=2 page=65536 turns=1926"
        digest = "APK v2 digest worker=1 page=65536 turns=1923"
        finish = f"APK v2 finish ms=Some(152) size={size} accepted=true"

        def check(*lines):
            return scan("\n".join((begin, *lines, finish)), arm=False, cpus=4, size=size, strict=True)

        expected = {"elapsed_ms": 132, "online_workers": 3, "scan_workers": [1, 2],
                    "worker_turns": 1926, "page_bytes": 65536,
                    "content_turns": 1926, "digest_worker": 1, "digest_turns": 1923}
        self.assertEqual(check(content, digest), expected)
        self.assertEqual(check(content)["scan_workers"], [2])
        partial = digest.replace("1923", "3")
        rest = content.replace("1926", "1920")
        self.assertEqual(check(content, partial, rest)["worker_turns"], 3846)
        paired = probe["apk_foss_stream"].require_parallel_hashes
        paired(check(content, digest), size)
        for incomplete in (None, check(content), check(content, partial, rest),
                           check(content.replace("1926", "1925"), digest)):
            with self.assertRaises(RuntimeError):
                paired(incomplete, size)
        self.assertEqual(check(content.replace("1926", "6"), digest, rest)["worker_turns"], 1926)
        for wrong in ((digest,), (digest, content), (content, digest, digest),
                      (content, content, digest), (content, digest, content),
                      (content, partial, content), (content, partial, rest.replace("1920", "1921")),
                      (content, digest.replace("1923", "1924")),
                      (content.replace("1926", "1928"), partial), (content, digest.replace("1923", "0")),
                      (content, digest.replace("worker=1", "worker=2")),
                      (content, digest.replace("worker=1", "worker=0"))):
            with self.assertRaises(RuntimeError):
                check(*wrong)

    def test_stream_input_accepts_both_backings_and_checks_the_fixed_six_dex_budget(self):
        report = probe["apk_foss_stream"].input_report
        size = probe["APK"][1]
        lookup = f"APK input lookup start=Some(10) end=Some(20) size={size}"
        verified = "APK input verified ms=Some(250)"
        linked = ("APK input linked source_calls=0 source_bytes=0 "
                  "page_calls=317 page_bytes=20681332 selected=19495101")
        text = "\n".join((lookup, verified, linked, "APK stream Install"))
        self.assertIsNone(report("", size=size))
        with self.assertRaises(RuntimeError):
            report("", size=size, strict=True)
        expected = {"backing": "resident", "metadata_ms": 10, "verify_ms": 230, "review_ms": 240,
                    "source_calls": 0, "source_bytes": 0, "dex_page_calls": 317,
                    "dex_page_bytes": 20681332, "zip_payload_bytes": 19495101}
        self.assertEqual(report(text, size=size, strict=True), expected)
        deferred = text.replace("calls=0 source_bytes=0", "calls=11207 source_bytes=127314067")
        expected.update(backing="ranges", source_calls=11207, source_bytes=127314067)
        self.assertEqual(report(deferred, size=size), expected)
        for old, new in ((lookup, ""), (linked, ""), (verified, verified + "\n" + verified),
                         ("Some(10)", "None"), ("Some(20)", "Some(9)"),
                         ("Some(250)", "Some(19)"), (str(size), "10"), ("calls=0", "calls=1"),
                         ("source_bytes=0", "source_bytes=1"), ("317", "734"),
                         ("20681332", "47963054"), ("19495101", "0"),
                         ("APK stream Install", "APK stream Install\n" + verified)):
            with self.assertRaises(RuntimeError):
                report(text.replace(old, new), size=size)

    def test_check_input_rejects_other_modes_before_contacting_a_source(self):
        for flags in ([], ["--review"], ["--attach", "--arm"]):
            argv = ["prologue", "--out", "unused", "--check-input", "--download", *flags]
            with patch.object(sys, "argv", argv), patch.object(sys, "stderr", new_callable=StringIO), \
                    patch.object(probe["subprocess"], "run") as run:
                with self.assertRaises(SystemExit):
                    probe["main"]()
                run.assert_not_called()

    def test_parallel_hashes_enable_both_required_counters(self):
        argv = ["prologue", "--out", "unused", "--stream-launch", "--cpus", "4",
                "--check-parallel-hashes", "--apk", "unused.apk"]
        selected = []
        with patch.object(sys, "argv", argv), patch.dict(probe["main"].__globals__, {
            "check": lambda args, path: selected.append((args, path))
        }):
            probe["main"]()
        self.assertEqual(len(selected), 1)
        args, path = selected[0]
        self.assertTrue(args.check_parallel_hashes and args.check_input and args.check_scan)
        self.assertEqual((args.cpus, path), (4, Path("unused.apk")))

    def test_parallel_hashes_require_four_x86_cpus_and_actual_execution(self):
        for flags in ([], ["--review"], ["--stream-launch", "--arm"], ["--stream-launch"],
                      ["--stream-launch", "--cpus", "3"],
                      ["--stream-launch", "--cpus", "4", "--verify-only"]):
            argv = ["prologue", "--out", "unused", "--check-parallel-hashes", "--download", *flags]
            with (
                patch.object(sys, "argv", argv),
                patch.object(sys, "stderr", new_callable=StringIO),
                patch.object(probe["subprocess"], "run") as run,
            ):
                with self.assertRaises(SystemExit):
                    probe["main"]()
                run.assert_not_called()

    def test_recording_is_limited_to_local_pinned_four_cpu_launches_on_kvm(self):
        common = ["prologue", "--out", "unused", "--stream-launch", "--record-stream"]
        mode = ["--cpus", "4", "--check-parallel-hashes"]
        for flags in (["--apk", "file", "--cpu-accelerator", "kvm"],
                      ["--apk", "file", "--cpu-accelerator", "tcg", *mode],
                      ["--download", "--cpu-accelerator", "kvm", *mode],
                      ["--apk", "file", "--verify-only", "--cpu-accelerator", "kvm", *mode]):
            with patch.object(sys, "argv", common + flags), patch.object(sys, "stderr", new_callable=StringIO), \
                    patch.object(probe["subprocess"], "run") as run:
                with self.assertRaises(SystemExit):
                    probe["main"]()
                run.assert_not_called()

    def test_check_scan_only_accepts_the_x86_stream_scenario(self):
        for flags in ([], ["--review"], ["--stream-launch", "--arm"]):
            argv = ["prologue", "--out", "unused", "--check-scan", "--download", *flags]
            with patch.object(sys, "argv", argv), patch.object(sys, "stderr", new_callable=StringIO), \
                    patch.object(probe["subprocess"], "run") as run:
                with self.assertRaises(SystemExit):
                    probe["main"]()
                run.assert_not_called()

    def test_stream_conflicts_rejected_before_seeding_or_downloading(self):
        for flags in (["--arm", "--frozen-home"], ["--register"], ["--review"], ["--attach"]):
            argv = ["prologue", "--out", "unused", "--stream-launch", "--download", *flags]
            with patch.object(sys, "argv", argv), patch.object(sys, "stderr", new_callable=StringIO), \
                    patch.object(probe["subprocess"], "run") as run:
                with self.assertRaises(SystemExit) as outcome:
                    probe["main"]()
                self.assertEqual(outcome.exception.code, 2)
                run.assert_not_called()


if __name__ == "__main__":
    unittest.main()
