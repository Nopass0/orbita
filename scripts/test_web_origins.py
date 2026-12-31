"""Navigation reports must keep proxy and site status codes distinct."""
from unittest import TestCase, main

from web_origins import (HOSTS, WATCH, address_keys, diagnostics, observe, observe_after_publication, plan,
                         play_check, play_observed, scripts_published, settlement, wait_for_sample)


START = "web-online: start 8 site.test\n"
BOOT = "UEFI entry reached\ndesktop: v8 runtime pinned (direct ORBIMG)\n"
RESPONSE = "web-online: done 8 200 500 site.test text/html\n"
WORKER = ("web-online: v8 memory 131072 50331648 1\r\n"
          "desktop: v8 worker started\n"
          "desktop: v8 direct image entered\n"
          "desktop: v8 reply committed (direct ORBIMG)\n"
          "web-online: v8 first-reply 2468\n")
PUBLICATION = ("web-online: scripts 3000000 2 published 0\n"
               "web-online: page 3000100 2 busy 534 127 5 15 0 0 0 0\n")


class OriginTests(TestCase):
    def test_public_and_explicit_script_probes_provision_native_workers(self):
        import runpy
        from pathlib import Path
        from unittest.mock import patch
        path = str(Path(__file__).with_name("qemu-web-online.py"))
        with patch("gui_fixture.run") as run:
            online = runpy.run_path(path)["main"]
            for options in (["--origins"], ["--watch-pages", "--phone"],
                            ["--watch-pages", "--settle-seconds", "75", "--observe-after", "6"],
                            ["--origins", "--scripts", "--settle-seconds", "150"], ["--scripts"]):
                with patch("sys.argv", [path, "--out", "unused", *options]):
                    online()
                self.assertEqual(run.call_args.kwargs["memory_mib"], 3072)
                self.assertEqual(run.call_args.kwargs["cpus"], 2)
            watch = [path, "--out", "unused", "--watch-pages", "--scripts", "--settle-seconds",
                     "75", "--observe-after", "30", "--check-playback", "frames"]
            with patch("sys.argv", watch):
                online()
            run.reset_mock()
            for extra in (["--phone"], ["--proxy"], ["--observe-after", "9"],
                          ["--check-playback", "unrestricted"], ["--observe-after", "0"]):
                with patch("sys.argv", watch + extra), patch("sys.stderr"), self.assertRaises(SystemExit):
                    online()
            for arg in ("--watch-pages", "--scripts"):
                with patch("sys.argv", [a for a in watch if a != arg]), patch("sys.stderr"), self.assertRaises(SystemExit):
                    online()
            for options in (["--scripts"], ["--settle-seconds", "151"], ["--actions"],
                            ["--observe-after", "6"], ["--settle-seconds", "1", "--observe-after", "-1"],
                            ["--settle-seconds", "1", "--observe-after", "151"]):
                with patch("sys.argv", [path, "--out", "unused", "--origins", *options]), \
                        patch("sys.stderr"), self.assertRaises(SystemExit):
                    online()
            run.assert_not_called()

    def test_script_overflow_reports_only_bounded_observations_from_a_failed_ticket(self):
        error = "web-online: error 9 SCRIPT_SIZE\n"
        cap = "web-online: timing 9 script_gzip 421 8388608\n"
        band = "web-online: timing 9 script_declared_mib 422 10\n"
        log = RESPONSE + cap + band + error
        self.assertEqual(diagnostics(log, 8)["script_overflows"],
                         [dict(stage="gzip", limit_bytes=8388608, declared_mib_band=10)])
        sample = diagnostics(RESPONSE + cap.replace("8388608", "12582912") + error, 8)
        self.assertEqual(sample["script_overflows"], [dict(stage="gzip", limit_bytes=12582912)])
        for stage in ("wire", "inflate"):
            sample = diagnostics(RESPONSE + cap.replace("gzip", stage) + error, 8)
            self.assertEqual(sample["script_overflows"], [dict(stage=stage, limit_bytes=8388608)])
        for text in (error, cap, cap + cap + error, cap + error.replace("9", "10"),
                     cap + error.replace("SCRIPT_SIZE", "HTTP_MEMORY"), cap + band * 2 + error,
                     cap.replace("gzip", "inflate") + band + error,
                     cap + band.replace(" 10", " 18") + error, cap + band.replace("422", "420") + error,
                     cap.replace("8388608", "12582913") + error,
                     cap.replace("8388608", "99999999") + error,
                     cap.replace("8388608", "8388608 /private?q=secret") + error):
            sample = diagnostics(RESPONSE + text, 8)
            self.assertNotIn("script_overflows", sample)
            self.assertNotIn("private", repr(sample))

    def test_late_scripts_follow_the_latest_published_page_only(self):
        row = "web-online: js-late 2 7 0 1 0 0 1 5 4 3 1\r\n"
        page = "web-online: page 6000000 2 idle 544 140 5 16 0 0 0 6\r\n"
        prefix = RESPONSE + PUBLICATION
        sample = diagnostics(prefix + row + page, 8)
        self.assertEqual(sample["late_scripts"], dict(
            elements=7, full_batches=0, shared_limit=1, request_denied=0,
            inline_denied=0, body_rejected=1, prepared=5, submitted=4,
            dom_errors=3, v8_exceptions=1))
        self.assertEqual(sample["script_sample"]["errors"], 0)
        self.assertEqual(sample["page_sample"]["errors"], 6)
        for invalid in (row + page + row, row + row + page, row + page + page,
                        row.replace("late 2", "late 3") + page,
                        row + page.replace(" 2 idle", " 3 idle"),
                        row + page.replace(" idle ", " document "),
                        row + page.replace(" 6\r", " 3\r"),
                        row.replace(" 7 ", " 6 ") + page,
                        row.replace(" 7 ", " 33 ") + page,
                        row.replace(" 7 0 ", " 7 1 ") + page,
                        row.replace(" 4 3 1", " 0 3 1") + page,
                        row.replace(" 4 3 1", " 4294967296 3 1") + page,
                        row.replace(" 7 ", " 07 ") + page,
                        row.replace("\r", " private-value\r") + page):
            sample = diagnostics(prefix + invalid, 8)
            self.assertNotIn("late_scripts", sample, invalid)
            self.assertNotIn("private", repr(sample))
        self.assertNotIn("late_scripts", diagnostics(RESPONSE + row + page, 8))
        failed = prefix.replace("published", "failed")
        self.assertNotIn("late_scripts", diagnostics(failed + row + page, 8))

    def test_callback_intervals_are_attached_only_to_the_same_published_cost(self):
        publication = "web-online: scripts 3000000 2 published 0\r\n"
        cost = "web-online: js-cost 2 1 48 300 414 0 3 1 0 77 123 45 18750 0 167 34 0\r\n"
        base = WORKER + publication + cost
        row = "web-online: js-wait 2 1 2 1 0 0 3 1500 400 900 2 0\r\n"

        def sample(data):
            return diagnostics(data)["script_cost"].get("callback_waits")

        valid = sample(base + row)
        self.assertEqual(valid, dict(mode="pulse", url=2, css=1, entropy=0, canvas=0, short=3,
                                     pickup_us=1500, answer_us=400, longest_us=900, early=2, inline=0))
        control = "web-online: js-wait 2 0 2 1 0 0 3 1500 400 900 0 0\r\n"
        self.assertEqual(sample(base + control)["mode"], "control")
        inline = "web-online: js-wait 2 2 2 1 0 0 3 1500 400 900 2 1\r\n"
        self.assertEqual(sample(base + inline)["mode"], "inline_url")
        self.assertEqual(sample(base + inline)["inline"], 1)
        for invalid in [inline.replace(" 2 1\r", " 2 0\r"), inline.replace(" 2 1\r", " 2 3\r"),
                        inline.replace("wait 2 2", "wait 2 3")]:
            self.assertIsNone(sample(base + invalid))
        zero = "web-online: js-wait 2 0" + " 0" * 10 + "\r\n"
        self.assertEqual(sample(base + zero)["url"], 0)
        for invalid in [base, base + row + row, base + "\n" + row, base + row + cost,
                        WORKER + cost + row, base.replace("published", "failed") + row,
                        base + row.replace("wait 2", "wait 3"), base + row.replace("2 1 2", "2 0 2"),
                        base + row.replace("2 1 2", "2 1 256"), base + row.replace(" 3 ", " 1 "),
                        base + row.replace(" 3 ", " 4 "), base + row.replace(" 900 ", " 2000 "),
                        base + row.replace(" 900 ", " 200 "), base + row.replace(" 900 ", " 0900 "),
                        base + row.replace(" 1500 ", " 120000001 "), base + row.replace(" 2 0\r", " 2 1\r"),
                        base + row.replace(" 900 ", " private "), base + row.replace(" 2 0\r", " 2 0 0\r")]:
            self.assertIsNone(sample(invalid), invalid)
            self.assertNotIn("private", repr(diagnostics(invalid)))

    def test_dom_diagnostics_must_describe_the_same_late_sample(self):
        page = "web-online: page 6000000 2 idle 544 140 5 16 0 0 0 6\r\n"
        row = "web-online: js-late 2 7 0 1 0 0 1 5 4 3 1\r\n"
        detail = "web-online: js-dom 2 2 0 2 75 1 1 4 3 0 544 2 0 1 0 2 0 0 0 0 0\r\n"

        def parse(record):
            return diagnostics(RESPONSE + PUBLICATION + record + row + page, 8)["late_scripts"]

        plain = parse("")
        valid = parse(detail)
        self.assertEqual(valid["first_error_reply"], dict(
            reply=2, submitted_before=0, submitted_here=2, nodes=75, dom_errors=1, v8_exceptions=1))
        self.assertEqual(valid["last_error_reply"], dict(
            reply=4, submitted_before=3, submitted_here=0, nodes=544, dom_errors=2, v8_exceptions=0))
        self.assertEqual(valid["dom_sources"]["event"], 2)
        self.assertEqual(valid["dom_sources"]["console_error"], 1)
        once = "web-online: js-dom 2 1 0 3 25 3 1 1 0 3 25 3 1 0 0 0 0 0 0 0 3\r\n"
        self.assertEqual(parse(once)["dom_sources"]["unclassified"], 3)
        for invalid in [detail + detail, detail + "\r\n", detail.replace("dom 2", "dom 3"),
                        detail.replace("2 0 2 75", "0 0 2 75"),
                        detail.replace("4 3 0 544", "4 3 2 544"),
                        detail.replace("4 3 0 544", "4 1 0 544"),
                        detail.replace("4 3 0 544", "4 3 0 12289"),
                        detail.replace("4 3 0 544", "2 3 0 544"),
                        detail.replace("4 3 0 544", "4294967296 3 0 544"),
                        detail.replace("1 0 2 0", "1 0 1 0"),
                        detail.replace("1 0 2 0", "1 0 02 0"),
                        detail.replace("1 0 2 0", "1 0 private 0"),
                        detail.replace("75 1 1", "75 1 2"),
                        detail.replace("75 1 1", "75 0 0"),
                        detail.replace("75 1 1", "75 2 1"),
                        once.replace("1 0 3", "1 1 3")]:
            self.assertEqual(parse(invalid), plain, invalid)
        interrupted = diagnostics(RESPONSE + PUBLICATION + detail + row + page + detail, 8)
        self.assertNotIn("late_scripts", interrupted)

    def test_late_v8_codes_are_bound_to_one_document_and_one_reply(self):
        page = "web-online: page 6000000 2 idle 544 140 5 16 0 0 0 6\n"
        late = "web-online: js-late 2 7 0 1 0 0 1 5 4 3 1\n"
        dom = "web-online: js-dom 2 2 0 2 75 1 1 4 3 0 544 2 0 1 0 2 0 0 0 0 0\n"
        row = f"web-online: js-late-kinds 2 2 0 2 0 0 0 1 0 0 0 0 0 0 {0x1314c} 0 1\n"

        def parse(record):
            log = RESPONSE + PUBLICATION + record + dom + late + page
            return diagnostics(log, 8)["late_scripts"]

        plain = parse("")
        result = parse(row)["first_exception_reply"]
        self.assertEqual(result["reply"], 2)
        self.assertEqual(result["kinds"]["type"], 1)
        self.assertEqual(result["api_clues"]["type"], dict(
            script=1, operation="read_undefined", api="appendChild", source_kind="inline_classic"))
        extra = row.rstrip() + " 0 0\n"
        self.assertEqual(parse(extra), parse(row))
        other = "web-online: js-late-kinds 2 2 0 2 0 0 0 0 0 0 1 0 0 0 0 0 0"
        legacy = parse(other + "\n")["first_exception_reply"]
        self.assertNotIn("first_other", legacy)
        for category, label in ((1, "empty"), (7, "error"), (11, "derived_error"),
                                (16, "invalid_state"), (17, "quota_exceeded"), (24, "network"),
                                (25, "definition_limit"), (26, "storage_limit"),
                                (32, "history_limit"), (39, "random_bytes")):
            chosen = parse(f"{other} {2 << 16 | category} 2\n")["first_exception_reply"]
            self.assertEqual(chosen, dict(legacy, first_other=dict(
                script=2, category=label, source_kind="external_classic")))
        for bad in ("1", "0 1", "1 1", "65536 1", "65576 1", "65537 0", "65537 3",
                    "196609 1", "65537 1 0", "65537 01", "4294967297 1", "unknown 1"):
            self.assertEqual(parse(f"{other} {bad}\n"), plain)
        self.assertEqual(parse(row.rstrip() + " 65543 1\n"), plain)
        for bad in [row + row, row + "\n", row.replace("kinds 2", "kinds 3"),
                    row.replace("2 2 0 2", "2 3 0 2"), row.replace("2 2 0 2", "2 2 0 3"),
                    row.replace("2 2 0 2", "2 2 1 2"), row.replace("2 2 0 2", "2 02 0 2"),
                    row.replace("2 2 0 2", "2 2 4294967296 2"),
                    row.replace(str(0x1314c), "privateValue"), row.replace(str(0x1314c), "0"),
                    row.replace(str(0x1314c), str(0x3314c)),
                    row.replace(str(0x1314c), str(0x13fff)), row[:-2] + "5\n",
                    row[:-2] + "0\n", row.replace(" 0 0 0 1 0", " 0 0 1 1 0")]:
            self.assertEqual(parse(bad), plain, bad)
            self.assertNotIn("privateValue", repr(parse(bad)))
        self.assertNotIn("late_scripts", diagnostics(RESPONSE + PUBLICATION + dom + late + page + row, 8))

    def test_v8_memory_refusal_is_distinct_from_a_previous_worker(self):
        log = (WORKER + PUBLICATION + RESPONSE + "desktop: v8 worker stopped exit=125\n"
               "web-online: v8 memory 120000 60000000 0\n"
               "web-online: v8 memory 1 2 1 private-value\n"
               "web-online: v8 first-reply 987 private-value\n"
               "web-online: scripts 3200000 3 failed 0\n"
               "web-online: page 3200100 3 engine 232 21 1 48 0 0 0 0\n")
        sample = diagnostics(log, 8)
        self.assertEqual(sample["v8"], dict(started=0, entered=0, replies=0, stops_after_start=0,
                                             direct=False, free_frames=120000,
                                             free_heap_bytes=60000000, memory_ok=False))
        self.assertEqual(settlement(dict(result="html"), sample), "document_failed")
        self.assertNotIn("private", repr(sample))
        self.assertNotIn("site.test", repr(sample))
        self.assertNotIn("script_sample", diagnostics(log, 9))

    def test_first_native_reply_does_not_prove_publication(self):
        from unittest.mock import Mock
        serial = Mock()

        def capture(log, boot=BOOT):
            # The prior document finished while the address was being typed.
            serial.read_text.return_value = boot + WORKER + PUBLICATION + RESPONSE + log
            report = dict(result="html", ticket=8)
            wait_for_sample(serial, len(boot), report, 0)
            return report

        early = capture(WORKER)
        self.assertEqual(early["sample"]["v8"]["first_reply_ms"], 2468)
        self.assertTrue(early["sample"]["v8"]["direct"])
        self.assertFalse(scripts_published(early))
        self.assertTrue(scripts_published(capture(WORKER + PUBLICATION)))
        self.assertFalse(scripts_published(capture(WORKER + PUBLICATION, "UEFI entry reached\n")))
        for data in (PUBLICATION, PUBLICATION + WORKER, WORKER * 2 + PUBLICATION,
                     WORKER.replace("direct image entered", "missing") + PUBLICATION,
                     WORKER.replace("50331648 1", "50331647 0") + PUBLICATION,
                     WORKER + "web-online: scripts 1000000 1 published 0\n" + PUBLICATION,
                     WORKER + PUBLICATION.replace("published 0", "published 3"),
                     WORKER + PUBLICATION.replace("published 0", "failed 0"),
                     WORKER + PUBLICATION.replace("2 busy", "3 busy"),
                     WORKER + PUBLICATION.replace("2 busy", "2 timeout")):
            self.assertFalse(scripts_published(capture(data)))
        stopped = capture(WORKER + "desktop: v8 worker stopped exit=125\n")
        self.assertEqual(stopped["sample"]["v8"]["stops_after_start"], 1)
        self.assertFalse(scripts_published(stopped))

    def test_strict_probe_preserves_both_html_results_when_first_script_fails(self):
        import json
        from pathlib import Path
        from tempfile import TemporaryDirectory
        from types import SimpleNamespace
        from unittest.mock import Mock, patch
        from gui_fixture import gui
        from web_origins import probe
        args = SimpleNamespace(phone=False, origin_site="both", watch_pages=False, cpu_accelerator="kvm",
                               scripts=True, seconds=1, settle_seconds=1, observe_after=6, check_playback=None)
        with TemporaryDirectory() as work:
            root = Path(work)
            serial = root / "serial.log"
            serial.write_text(BOOT)
            pages = iter([(1, HOSTS[0], PUBLICATION.replace("published 0", "published 1")),
                          (2, HOSTS[1], PUBLICATION.replace(" 2 ", " 3 "))])

            def submit(*_args, **_kwargs):
                ticket, host, publication = next(pages)
                with serial.open("a") as log:
                    log.write(f"web-online: start {ticket} {host}\n"
                              f"web-online: done {ticket} 200 500 {host} text/html\n"
                              + WORKER + publication)

            qmp = Mock()
            qmp.call.side_effect = submit
            with patch.dict(gui, wait_for_gui_cycles=Mock()), \
                    patch("gui_fixture.actions", return_value=(None, None, Mock(), None)), \
                    patch("web_origins.time.sleep") as pause, \
                    patch("builtins.print") as output, self.assertRaisesRegex(RuntimeError, "V8"):
                probe(qmp, root, root, None, args, Mock(return_value=(Mock(), None)))
            reports = json.loads((root / "origins.json").read_text())
            self.assertEqual([r["guest"] for r in reports],
                             [{"cpus": 2, "memory_mib": 3072, "accelerator": "kvm"}] * 2)
            self.assertEqual([r["status"] for r in reports], [200, 200])
            self.assertEqual([r["settle"]["status"] for r in reports],
                             ["published_with_errors", "published"])
            self.assertEqual([r["sample"]["v8"]["document"] for r in reports], [2, 3])
            self.assertEqual([r["after_publication"]["document"] for r in reports], [2, 3])
            self.assertEqual(pause.call_count, 2)
            output.assert_called_with("BROWSER_ONLINE_ORIGINS_HTML_PASS", flush=True)

    def test_frame_gate_confirms_one_native_shortcut_on_the_pinned_guest_only(self):
        import json
        from contextlib import nullcontext
        from pathlib import Path
        from tempfile import TemporaryDirectory
        from types import SimpleNamespace
        from unittest.mock import Mock, patch
        from gui_fixture import gui
        from web_origins import probe
        args = SimpleNamespace(phone=False, origin_site="youtube", watch_pages=True, cpu_accelerator="kvm",
                               scripts=True, seconds=1, settle_seconds=1, observe_after=10,
                               check_playback="frames")
        for variant in ("moving", "still", "unverified", "blocked"):
            with self.subTest(variant=variant), TemporaryDirectory() as work:
                root = Path(work)
                serial = root / "serial.log"
                serial.write_text(BOOT if variant != "unverified" else "UEFI entry reached\n")
                def submit(*_args, **_kwargs):
                    with serial.open("a") as log:
                        log.write(f"web-online: start 8 {HOSTS[0]}\n"
                                  f"web-online: done 8 200 500 {HOSTS[0]} text/html\n"
                                  + WORKER + PUBLICATION
                                  + "web-online: playback 2 0 0 0 0 0 0 0 0 0 1 0 0 0 0 0 0\n")
                        if variant != "blocked":
                            log.write("web-online: decoder 2 1 0 0 0 1 0 0 0 0 1 0 0 0\n")
                def press(*codes):
                    if codes == ("ctrl", "shift", "u"):
                        with serial.open("a") as log:
                            frames = "30 28 410 430" if variant == "moving" else "1 0 0 0"
                            log.write(f"web-online: decoder 2 0 1 1 0 1 1 1 0 0 {frames}\n")
                key = Mock(side_effect=press)
                qmp = Mock()
                qmp.call.side_effect = submit
                expected = (nullcontext() if variant == "moving" else
                            self.assertRaisesRegex(RuntimeError, "V8" if variant == "unverified" else "Play"))
                with patch.dict(gui, wait_for_gui_cycles=Mock()), \
                        patch("gui_fixture.actions", return_value=(None, None, Mock(), None)), \
                        patch("web_origins.time.sleep"), patch("builtins.print"), expected:
                    probe(qmp, root, root, None, args, Mock(return_value=(key, None)))
                self.assertEqual([call.args for call in key.call_args_list if "ctrl" in call.args],
                                 [] if variant in {"blocked", "unverified"} else [("ctrl", "shift", "u")])
                report, = json.loads((root / "origins.json").read_text())
                self.assertEqual(report["play_check"]["script"], "autoplay_denied")
                self.assertEqual(play_observed(report, "frames"), variant == "moving")

    def test_cold_and_same_tab_runs_use_identical_targets(self):
        for watch in [True, False]:
            yt, tw = plan("both", watch)
            self.assertEqual(plan("youtube", watch), [yt])
            self.assertEqual(plan("twitch", watch), [tw])
            self.assertEqual(tw[0], HOSTS[1])
            self.assertEqual(tw[1:], ("/nasa", "channel") if watch else ("/", "home"))
        with self.assertRaises(ValueError):
            plan("untrusted", True)

    def test_document_then_script_are_timed_independently(self):
        report = {"ticket": 8, "result": "html"}
        before = ("web-online: scripts 5000 1 published 0\n"
                  "web-online: page 5100 1 idle 1 1 1 1 0 0 0 0\n"
                  "web-online: timing 8 start 10000 0\n"
                  "web-online: timing 8 transfer 12000 500\n"
                  "web-online: done 8 200 500 site.test text/html\n")
        self.assertIsNone(settlement(report, diagnostics(before, 8)))
        document = before + "web-online: page 15900 2 document 433 12 5 14 0 0 0 0\n"
        early = diagnostics(document, 8)
        self.assertEqual(early["document_sample"]["since_request_ms"], 5.9)
        self.assertEqual(early["document_sample"]["sheets"], 5)
        self.assertNotIn("script_sample", early)
        self.assertIsNone(settlement(report, early))
        final = (document + "web-online: scripts 23500 2 published 0\n"
                 "web-online: page 24000 2 busy 534 127 5 15 0 0 0 0\n")
        sample = diagnostics(final, 8)
        self.assertEqual(settlement(report, sample), "published")
        self.assertEqual(sample["script_sample"]["since_request_ms"], 13.5)
        self.assertEqual(sample["page_sample"]["since_request_ms"], 14)
        self.assertIsNone(settlement(report, diagnostics(final.replace("23500 2", "23500 1"), 8)))
        self.assertEqual(settlement(report, diagnostics(final.replace("published 0", "published 3"), 8)),
                         "published_with_errors")
        self.assertEqual(settlement(report, diagnostics(final.replace("2 busy", "2 timeout"), 8)),
                         "document_failed")
        self.assertEqual(settlement(report, diagnostics(final.replace("published", "failed"), 8)),
                         "script_failed")

    def test_settle_reports_absence_of_a_result_and_preserves_http_refusals(self):
        from unittest.mock import Mock, patch
        serial = Mock()
        serial.read_text.return_value = (
            "UEFI entry reached\nweb-online: timing 8 start 10000 0\n"
            "web-online: done 8 429 51 site.test text/html\n")
        denied = dict(result="http_response", status=429, ticket=8)
        with patch("web_origins.time.sleep", side_effect=AssertionError):
            wait_for_sample(serial, 0, denied, 45)
        self.assertEqual(denied["status"], 429)
        self.assertEqual(denied["settle"]["status"], "not_html")
        self.assertFalse(scripts_published(denied))
        self.assertEqual(serial.read_text.call_count, 1)
        serial.read_text.return_value = serial.read_text.return_value.replace("429", "200")
        empty = dict(result="html", ticket=8)
        with patch("web_origins.time.monotonic", side_effect=[0, 7]):
            wait_for_sample(serial, 0, empty, 6)
        self.assertEqual(empty["settle"]["status"], "timeout")
        self.assertEqual(empty["sample"]["replies"], 1)
        self.assertNotIn("site.test", repr(empty))

    def test_observation_keeps_initial_verdict_and_reports_later_native_video_separately(self):
        from copy import deepcopy
        from unittest.mock import Mock, patch
        initial = (BOOT + START + RESPONSE + WORKER
                   + "web-online: media 2 1 0 0 0 0 0 0 0 0 0\n"
                   + "web-online: playback 2 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n"
                   + PUBLICATION.replace("published 0", "published 2"))
        serial = Mock()
        serial.read_text.return_value = initial
        report = dict(result="html", ticket=8)
        wait_for_sample(serial, len(BOOT), report, 10)
        original = deepcopy(report)
        serial.read_text.return_value = (initial
            + "web-online: done 9 206 78422 private.test video/mp4\n"
            + "web-online: error 10 BODY_SIZE\nweb-online: error 11 private-reason\n"
            + "web-online: media 2 3 2 1 1 5 0 0 0 1 1\r\n"
            + "web-online: playback 2 1 2 3 4 5 6 1 0 0 0 0 1 1 0 1 1\r\n"
            + "web-online: video 5000100 42 1 0 0\n"
            + "web-online: js-late 2 2 0 0 0 0 0 2 2 0 0\n"
            + "web-online: page 6000000 2 idle 544 140 5 16 0 0 0 0\n")
        with patch("web_origins.time.sleep") as pause, \
                patch("web_origins.time.monotonic", side_effect=[2, 8.01]):
            observe_after_publication(serial, len(BOOT), report, 6)
        pause.assert_called_once_with(6)
        self.assertFalse(scripts_published(report))
        after = report.pop("after_publication")
        self.assertEqual(report, original)
        self.assertEqual(report["sample"]["videos"], [])
        self.assertEqual(report["sample"]["media"]["mse_appends"], 0)
        self.assertEqual(after["observed_ms"], 6010)
        self.assertEqual(after["status"], "observed")
        latest = after["sample"]
        self.assertEqual(report["sample"]["playback"]["native_surface_play"], 0)
        self.assertEqual(latest["playback"]["native_surface_play"], 1)
        self.assertEqual(latest["media"], dict(video_elements=3, selected_sources=2, blob_sources=1,
                         mse_opens=1, mse_appends=5, mse_rejections=0, mse_quota_errors=0,
                         mse_decode_errors=0, mse_attached=1, mse_indexed=1))
        self.assertEqual(latest["late_scripts"]["submitted"], 2)
        self.assertNotIn("late_scripts", report["sample"])
        self.assertEqual(latest["page_sample"]["state"], "idle")
        self.assertEqual(latest["responses"]["media"]["statuses"], {"206": 1})
        self.assertEqual(latest["transport_errors"], {"BODY_SIZE": 1, "NETWORK": 1})
        self.assertEqual(latest["errors"], 2)
        self.assertEqual(latest["videos"][0]["submitted"], 1)
        self.assertNotIn("private", repr(after))

    def test_decoder_requires_a_single_valid_sample_from_the_same_document(self):
        base = RESPONSE + PUBLICATION
        good = "web-online: decoder 2 0 1 1 0 1 1 1 0 0 43 38 479 502\r\n"
        sample = diagnostics(base + good, 8)
        self.assertEqual(sample["decoder"], dict(target=0, keys=1, accepted=1,
                         live_pending=0, loaded=1, play_called=1, playing=1, waiting=0, failed=0,
                         submitted=43, run_frames=38, run_media_ms=479, run_wall_ms=502))
        for row in (
                good.replace("decoder 2 ", "decoder 3 "),
                good.replace("43 38", "43 44"),
                good.replace("43 38", "43 1"),
                good.replace("479 502", "479 33"),
                good.replace("43 38", "4294967296 38"),
                good.replace("0 1 1 0", "0 0 1 0", 1),
                good.replace("0 1 1 0", "1 1 1 0", 1),
                good.replace("0 1 1 0", "3 1 1 0", 1),
                good.replace("0 1 1 0", "4 1 1 0", 1),
                good.replace("1 1 1 0 0", "1 0 1 0 0"),
                good.replace("1 1 1 0 0", "0 1 1 0 0"),
                good.replace("1 1 1 0 0", "1 1 2 0 0"),
                good.replace("479", "0479"), good.replace("479", "-1"),
                good.rstrip() + " secret.example"):
            self.assertNotIn("decoder", diagnostics(base + row, 8), row)
        self.assertNotIn("decoder", diagnostics(base + good + good.rstrip() + " private", 8))
        self.assertNotIn("decoder", diagnostics(good + base, 8))

    def test_only_native_motion_can_satisfy_frames_even_after_autoplay_denial(self):
        from unittest.mock import Mock, patch
        initial = (BOOT + START + RESPONSE + WORKER + PUBLICATION
                   + "web-online: playback 2 0 0 0 0 0 0 0 0 0 1 0 0 0 0 0 0\n"
                   + "web-online: decoder 2 0 0 0 0 0 0 0 0 0 0 0 0 0\n")
        ready = initial + "web-online: decoder 2 1 0 0 0 1 0 0 0 0 1 0 0 0\n"
        motion = "web-online: decoder 2 0 1 1 0 1 1 1 0 0 12 11 321 330\n"
        serial = Mock()
        serial.read_text.return_value = initial
        report = dict(result="html", ticket=8)
        wait_for_sample(serial, len(BOOT), report, 1)
        elapsed = 0
        def wait(delay):
            nonlocal elapsed
            elapsed += delay
            if elapsed == 9:
                serial.read_text.return_value = ready
        def submit(*codes):
            self.assertEqual(codes, ("ctrl", "shift", "u"))
            self.assertEqual(elapsed, 9)
            serial.read_text.return_value = ready + motion
            wait(.16)
        play = Mock(side_effect=submit)
        with patch("web_origins.time.sleep", side_effect=wait), \
                patch("web_origins.time.monotonic", side_effect=lambda: elapsed):
            observe_after_publication(serial, len(BOOT), report, 30, play)
        play.assert_called_once_with("ctrl", "shift", "u")
        self.assertEqual(elapsed, 30)
        self.assertTrue(scripts_published(report))
        after = report["after_publication"]
        self.assertEqual(after["play_key"], dict(target="video", sent_after_ms=9000))
        self.assertEqual(report["sample"]["decoder"]["loaded"], 0)
        report["play_check"] = play_check(report)
        self.assertEqual(report["play_check"], dict(status="advancing", script="autoplay_denied"))
        self.assertTrue(play_observed(report, "frames"))
        after["sample"]["videos"] = [dict(submitted=300, media_elapsed_ms=15000)]
        current = after["sample"]["decoder"]
        for fields, status in (
                (dict(keys=0, accepted=0), "key_unconfirmed"),
                (dict(accepted=0), "key_declined"),
                (dict(failed=1), "decoder_error"),
                (dict(run_frames=0, run_media_ms=0, run_wall_ms=0), "no_playing_frames"),
                (dict(run_frames=2), "insufficient_motion"),
                (dict(run_media_ms=99), "insufficient_motion"),
                (dict(run_wall_ms=99), "insufficient_motion"),
                (dict(run_frames=1, waiting=1), "waiting")):
            after["sample"]["decoder"] = dict(current, **fields)
            report["play_check"] = play_check(report)
            self.assertEqual(report["play_check"]["status"], status)
            self.assertFalse(play_observed(report, "frames"))
            self.assertTrue(play_observed(report, "request"))
        del after["sample"]["decoder"]
        report["play_check"] = play_check(report)
        self.assertFalse(play_observed(report, "frames"))
        self.assertEqual(report["play_check"]["status"], "no_decoder_sample")

    def test_automatic_play_check_avoids_input_without_a_visible_paused_surface(self):
        from unittest.mock import Mock, patch
        initial = BOOT + START + RESPONSE + WORKER + PUBLICATION
        serial = Mock()
        report = dict(result="html", ticket=8)
        serial.read_text.return_value = initial
        wait_for_sample(serial, len(BOOT), report, 1)
        ready = "web-online: decoder 2 2 0 0 0 0 0 0 0 0 0 0 0 0\n"
        play = Mock()
        with patch("web_origins.time.sleep"):
            for extra in ("", ready.rstrip() + " secret", ready.replace("decoder 2", "decoder 5"),
                          ready + WORKER,
                          ready + PUBLICATION.replace(" 2 ", " 5 "),
                          ready + PUBLICATION.replace(" busy ", " engine "),
                          "web-online: decoder 2 0 0 0 1 0 0 0 0 0 0 0 0 0\n",
                          "web-online: decoder 2 0 0 0 0 1 1 1 0 0 30 16 200 210\n",
                          "web-online: media 2 1 1 1 1 1 0 0 0 1 1\n"):
                serial.read_text.return_value = initial + extra
                observe_after_publication(serial, len(BOOT), report, 10, play)
                self.assertNotIn("play_key", report["after_publication"])
                self.assertNotIn("secret", repr(report))
                self.assertNotEqual(play_check(report)["status"], "advancing")
            play.assert_not_called()
            serial.read_text.return_value = initial + ready
            observe_after_publication(serial, len(BOOT), report, 10, play)
            play.assert_called_once_with("ctrl", "shift", "u")
            self.assertEqual(report["after_publication"]["play_key"]["target"], "live")
            self.assertEqual(play_check(report)["status"], "key_unconfirmed")
            play.reset_mock()
            serial.read_text.return_value = initial + ready.replace("2 2 0", "2 3 0")
            def wait_for_source(*_):
                serial.read_text.return_value += ("web-online: decoder 2 0 1 1 0 0 0 0 0 0 0 0 0 0\n"
                                                  "web-online: media 2 1 1 1 1 0 0 0 0 1 0\n")
            play.side_effect = wait_for_source
            observe_after_publication(serial, len(BOOT), report, 10, play)
            play.assert_called_once_with("ctrl", "shift", "u")
            self.assertEqual(report["after_publication"]["play_key"]["target"], "media_source")
            self.assertEqual(play_check(report)["status"], "awaiting_mse")

    def test_play_request_requires_policy_or_native_evidence_and_cannot_prove_frames(self):
        from web_origins import PLAYBACK_FIELDS
        for field, expected, seen in (
                (None, "no_request", False),
                ("play_unavailable", "unavailable", False),
                ("play_loading", "loading", False),
                ("play_requested", "command_not_observed", False),
                ("play_without_activation", "autoplay_denied", True),
                ("native_without_click", "native_denied", True),
                ("native_play_commands", "native_received", True),
                ("native_deferred_mse", "mse_deferred", True),
                ("native_surface_play", "surface_called", True)):
            counts = dict.fromkeys(PLAYBACK_FIELDS, 0)
            if field:
                counts[field] = 1
                if field.startswith("native_"):
                    counts["native_play_commands"] = 1
            sample = dict(playback=counts, page_sample=dict(state="busy"))
            report = dict(after_publication=dict(status="observed", sample=sample))
            report["play_check"] = play_check(report)
            self.assertEqual(report["play_check"]["script"], expected)
            self.assertEqual(play_observed(report, "request"), seen)
            self.assertFalse(play_observed(report, "frames"))
            sample["page_sample"]["state"] = "timeout"
            report["play_check"] = play_check(report)
            self.assertFalse(play_observed(report, "request"))

    def test_failure_operation_is_bounded_and_belongs_to_a_terminal_invalid_reply(self):
        from web_origins import terminal_worker
        start = BOOT + START + RESPONSE + WORKER + "web-online: v8-group 2 71\n" + PUBLICATION
        end = "web-online: v8-end 0 71 5 3 2 0 0 1 159623 1 0 0 0 0 0 0 0 0"
        for code, operation in [(1, "setup"), (4, "dispatch"), (16, "quality"),
                                (17, "message_port"), (25, "response"), (26, "timers")]:
            row = terminal_worker(start + end + f" reject {code}\n", 2)
            self.assertEqual(row["rejected_operation"], operation)
            self.assertEqual(row["phase"], "worker_invalid")
        for bad in ("0", "01", "10", "15", "27", "100", "script", "17 reject 2", "1 private"):
            self.assertIsNone(terminal_worker(start + end + " reject " + bad + "\n", 2))
        for changed in (end.replace("71 5", "71 4"), end.replace("5 3 2", "5 1 1"),
                        end.replace("end 0", "end 2"), end + " stop 5 0 0 0 0 0"):
            self.assertIsNone(terminal_worker(start + changed + " reject 26\n", 2))

    def test_late_worker_failure_keeps_only_the_last_matching_wire_counters(self):
        from copy import deepcopy
        from unittest.mock import Mock, patch
        start = BOOT + START + RESPONSE + WORKER + "web-online: v8-group 2 71\n" + PUBLICATION
        report = dict(result="html", ticket=8)
        serial = Mock()
        serial.read_text.return_value = start
        wait_for_sample(serial, len(BOOT), report, 5)
        original = deepcopy(report)
        end = "web-online: v8-end 0 71 5 3 2 1 5717377 1 159623 1 21 1 1 1 1 1 1 0\r\n"
        failure = "web-online: page 3598610 2 engine 179 21 1 112 0 0 0 0\n"
        serial.read_text.return_value = (start + end.replace("0 71", "2 70") + end + failure
                                          + "desktop: v8 worker stopped exit=private\n")
        with patch("web_origins.time.sleep"):
            observe_after_publication(serial, len(BOOT), report, 6)
        after = report.pop("after_publication")
        self.assertEqual(report, original)
        terminal = after["sample"]["v8_terminal"]
        self.assertEqual(terminal["exit"], "returned")
        self.assertEqual(terminal["phase"], "worker_invalid")
        self.assertEqual(terminal["sequence"], 3)
        self.assertEqual(terminal["completed_flushes"], 2)
        self.assertEqual(terminal["frame_largest"], 5717377)
        self.assertEqual(terminal["late_largest_done"], 159623)
        self.assertEqual(terminal["late_exceptions"], 1)
        self.assertEqual(terminal["last_service"], "load")
        self.assertEqual(terminal["callbacks"]["pause"], 0)
        self.assertNotIn("private", repr(after))
        self.assertNotIn("group", repr(terminal))
        self.assertEqual(after["sample"]["page_sample"]["state"], "engine")

    def test_v8_terminal_rejects_ambiguous_private_or_invalid_observations(self):
        binding = "web-online: v8-group 2 81\n"
        failure = "web-online: page 3598610 2 engine 179 21 1 112 0 0 0 0\n"
        end = "web-online: v8-end 2 81 3 3 2 1 5717377 1 159623 0 16 1 0 0 0 0 0 0\n"
        start = WORKER + binding + PUBLICATION
        seen = diagnostics(start + failure + end)["v8_terminal"]
        self.assertEqual((seen["exit"], seen["phase"]), ("exit_139", "callback_resumed"))
        self.assertNotIn("v8_terminal", diagnostics(start + end))
        self.assertNotIn("v8_terminal", diagnostics(WORKER + PUBLICATION + end + failure))
        for bad in [
            end + end, binding + end, end.rstrip() + " private\n", end.replace("81", "82"),
            end.replace("81 3", "81 10"), end.replace("5717377", "8388609"),
            end.replace("3 3 2", "3 3 4"), end.replace("159623 0", "159623 2"),
            end.replace("16 1", "17 1"), end.replace("16 1", "16 257"), end[:-3],
            end.replace("3 3 2", "3 4294967296 2"),
        ]:
            sample = diagnostics(start + failure + bad)
            self.assertNotIn("v8_terminal", sample)
            self.assertNotIn("private", repr(sample))

    def test_larger_terminal_needs_an_exact_matching_channel_limit(self):
        binding = "web-online: v8-group 2 81\n"
        grant = "web-online: v8-classic 81 12582912\n"
        failure = "web-online: page 3598610 2 engine 179 21 1 112 0 0 0 0\n"
        end = "web-online: v8-end 2 81 3 3 2 1 5717377 1 12582912 0 16 1 0 0 0 0 0 0\n"
        start = WORKER + binding + PUBLICATION + failure
        sample = diagnostics(start + grant + end)
        self.assertEqual(sample["v8"]["classic_source_limit"], 12582912)
        self.assertIn("v8_terminal", sample)
        for bad in ("", grant * 2, grant.replace("81", "82"), grant.replace("12582912", "12582913"),
                    grant.rstrip() + " private\n", binding + grant):
            sample = diagnostics(start + bad + end)
            self.assertNotIn("v8_terminal", sample)
            self.assertNotIn("classic_source_limit", sample["v8"])
            self.assertNotIn("private", repr(sample))
        self.assertNotIn("v8_terminal", diagnostics(start + grant + end.replace("12582912", "12582913")))
        small = grant.replace("12582912", "4194304")
        self.assertNotIn("v8_terminal", diagnostics(start + small + end.replace("12582912", "1")))

    def test_v8_stop_fault_categories_are_bounded_and_document_scoped(self):
        page = "web-online: page 3598610 2 engine 179 21 1 112 0 0 0 0\n"
        start = WORKER + "web-online: v8-group 2 81\n" + PUBLICATION + page
        end = "web-online: v8-end 2 81 1 5 4 1 5717377 1 157911 0 0 0 0 0 0 0 0 0"
        self.assertNotIn("stop", diagnostics(start + end)["v8_terminal"])
        observed = diagnostics(start + end + " stop 7 4 2 2 3 31\r\n")["v8_terminal"]
        self.assertEqual(observed["exit"], "exit_139")
        self.assertEqual(observed["stop"], dict(
            stage="cpu_exception", exception="page_absent", access="write",
            target="below_stack", stack="stack_low",
            vm_events=["mmap_no_memory", "mprotect_no_memory", "access_denied",
                       "brk_refused", "mapping_exit"]))
        for tail, expected in [
                ("7 1 0 0 3 0", "invalid_opcode"), ("7 2 0 0 4 0", "breakpoint_gate"),
                ("7 3 0 0 5 0", "general_protection"), ("7 5 3 4 4 2", "page_protection"),
                ("7 6 0 0 4 0", "other")]:
            result = diagnostics(start + end + " stop " + tail)["v8_terminal"]
            self.assertEqual(result["stop"]["exception"], expected)
        for stage in range(1, 7):
            result = diagnostics(start + end + f" stop {stage} 0 0 0 0 0")["v8_terminal"]
            self.assertIsNone(result["stop"]["exception"])
            self.assertIsNone(result["stop"]["stack"])
            self.assertEqual(result["stop"]["vm_events"], [])
        for bad in ["7 3 0 0 0 0", "7 4 0 0 1 0", "6 4 1 2 1 1", "7 0 0 0 4 0",
                    "6 0 0 0 3 0", "7 4 2 2 3 32", "7 2 1 0 4 0", "7 2 0 4 4 0",
                    "7 8 0 0 3 0", "8 4 2 2 3 0", "7 4 2 2 3 00", "7 4 2 2 3 0 private"]:
            result = diagnostics(start + end + " stop " + bad)
            self.assertNotIn("v8_terminal", result)
            self.assertNotIn("private", repr(result))
        wrong_exit = end.replace("end 2 ", "end 0 ")
        self.assertNotIn("v8_terminal", diagnostics(start + wrong_exit + " stop 7 4 2 2 3 0"))
        wrong_group = end.replace(" 81 ", " 82 ")
        self.assertNotIn("v8_terminal", diagnostics(start + wrong_group + " stop 7 4 2 2 3 0"))

    def test_callback_is_a_reported_native_exit_for_one_document_only(self):
        start = (WORKER + "web-online: v8-group 2 81\n" + PUBLICATION
                 + "web-online: page 3598610 2 engine 179 21 1 112 0 0 0 0\n")
        template = "web-online: v8-end {} 81 1 5 4 1 5717377 1 157911 0 0 0 0 0 0 0 0 0"
        suffix = " stop 5 0 0 0 0 10"
        for code, name in ((4, "heap_oom"), (5, "non_heap_oom"), (6, "fatal_error")):
            end = template.format(code)
            result = diagnostics(start + end + suffix)["v8_terminal"]
            self.assertEqual(result["exit"], f"exit_{117 + code}")
            self.assertEqual(result["stop"]["callback"], name)
            self.assertEqual(result["stop"]["vm_events"], ["mprotect_no_memory", "brk_refused"])
            self.assertEqual(result["completed_flushes"], 4)
            for bad in (end, end + " stop 7 2 0 0 3 0", end + " stop 6 0 0 0 0 0",
                        end + " stop 5 2 0 0 0 0", end + suffix + " secret",
                        end.replace(" 81 ", " 82 ") + suffix, (end + suffix + "\n") * 2):
                self.assertNotIn("v8_terminal", diagnostics(start + bad))
        for code in (2, 3):
            old = template.format(code) + (suffix if code == 2 else "")
            self.assertNotIn("callback", diagnostics(start + old)["v8_terminal"].get("stop", {}))
        self.assertNotIn("v8_terminal", diagnostics(start + template.format(7) + suffix))

    def test_observation_requires_publication_and_stays_with_its_document(self):
        from unittest.mock import Mock, patch
        serial = Mock()
        with patch("web_origins.time.sleep", side_effect=AssertionError):
            for status in ("not_html", "timeout", "document_failed", "script_failed", "not_requested"):
                report = dict(settle=dict(status=status))
                observe_after_publication(serial, 0, report, 6)
                self.assertNotIn("after_publication", report)
            observe_after_publication(serial, 0, {}, 0)
        serial.read_text.assert_not_called()
        initial = BOOT + START + RESPONSE + WORKER + PUBLICATION
        serial.read_text.return_value = initial
        report = dict(result="html", ticket=8)
        wait_for_sample(serial, len(BOOT), report, 10)
        with patch("web_origins.time.sleep"):
            serial.read_text.return_value = initial + PUBLICATION.replace(" 2 ", " 3 ")
            observe_after_publication(serial, len(BOOT), report, 6)
            self.assertEqual(report["after_publication"]["status"], "document_changed")
            self.assertNotIn("sample", report["after_publication"])
            self.assertTrue(scripts_published(report))
            for failure in ("PANIC:", "Exception Type", "UEFI entry reached"):
                serial.read_text.return_value = initial + failure
                with self.assertRaisesRegex(RuntimeError, "guest stopped"):
                    observe_after_publication(serial, len(BOOT), report, 6)

    def test_media_snapshot_requires_current_document_and_bounded_numeric_fields(self):
        good = "web-online: media 2 3 2 1 2 7 3 2 1 0 0\n"
        self.assertEqual(diagnostics(PUBLICATION + good)["media"]["mse_rejections"], 3)
        for bad in (good.replace("media 2", "media 1"), good.rstrip() + " private\n",
                    good.replace(" 7 ", " 4294967296 "), good.replace("3 2 1", "1 2 1"),
                    good.replace(" 0 0", " 0 1"), good.replace(" 0 0", " 2 2"), good[:-3]):
            sample = diagnostics(PUBLICATION + bad)
            self.assertNotIn("media", sample)
            self.assertNotIn("private", repr(sample))
        self.assertNotIn("media", diagnostics(good + RESPONSE + PUBLICATION, 8))

    def test_request_counts_are_separate_from_native_admission(self):
        base = "web-online: requests-profile 2"
        client = " 25 1 26 2 1 1 1 1 1 1 1 16 1 1 1 1 1 1 1 1"
        host = " 6 2 1 1 1 2 1 1 1"
        good = base + client + host + "\r\n"
        previous = base + " 0" * 29 + "\n"
        next_doc = good.replace("profile 2 ", "profile 20 ")
        profile = diagnostics(PUBLICATION + previous + good + next_doc)["request_profile"]
        self.assertEqual(profile["script"]["queued"], 16)
        self.assertEqual(profile["script"]["policy_rejected"], 2)
        self.assertEqual(profile["native"]["destination_rejected"], 2)
        self.assertEqual(profile["native"]["post_received"], 2)
        self.assertEqual(profile["native"]["cors_get_queued"], 1)
        self.assertNotIn("request_profile", diagnostics(PUBLICATION + next_doc))
        self.assertNotIn("request_profile", diagnostics(PUBLICATION))
        self.assertIn("request_profile", diagnostics(PUBLICATION + previous))
        for bad in [base, good[:-4], good.strip() + " private", good.strip() + " 0",
                    good.replace(" 25 ", " 025 "), good.replace(" 25 ", " -1 "),
                    good.replace(" 25 ", " 4294967296 "),
                    base + client + " 6 2 1 1 3 0 1 1 1", base + client + " 6 2 1 1 1 3 1 1 1",
                    base + client + " 1 7 1 1 1 2 1 1 1"]:
            report = diagnostics(PUBLICATION + good + bad)
            self.assertNotIn("request_profile", report)
            self.assertNotIn("private", repr(report))

    def test_playback_only_accepts_bounded_counts_of_the_current_document(self):
        good = "web-online: playback 2 1 2 3 4 5 6 7 8 9 10 11 12 4 1 3 3\n"
        state = diagnostics(PUBLICATION + good)["playback"]
        self.assertEqual(state["mse_unsupported"], 4)
        self.assertEqual(state["play_without_activation"], 10)
        self.assertEqual(state["native_play_commands"], 4)
        self.assertEqual(state["native_surface_play"], 3)
        for bad in (good.rstrip() + " private\n", good.replace(" 10 ", " 4294967296 "),
                    good.replace(" 10 ", " 010 "), good.replace(" 10 ", " -1 "),
                    good.replace(" 4 1 3 3", " 4 2 3 3"), good[:-3]):
            sample = diagnostics(PUBLICATION + good + bad)
            self.assertNotIn("playback", sample)
            self.assertNotIn("private", repr(sample))
        self.assertNotIn("playback", diagnostics(PUBLICATION + good.replace("playback 2", "playback 1")))
        self.assertNotIn("playback", diagnostics(good + RESPONSE + PUBLICATION, 8))

    def test_guest_sample_contains_only_bounded_diagnostic_fields(self):
        report = diagnostics(START + "web-online: error 8 private-value\n"
                             "web-online: page 100 5 busy 11 8 2 4 3 1 1 0\n"
                             "gui stats updates_per_s=9\n")
        self.assertEqual(report["cycles"], 1)
        self.assertEqual(report["page_sample"]["nodes"], 11)
        self.assertEqual(report["errors"], 1)
        for item in ["private-value", "site.test"]:
            self.assertNotIn(item, repr(report))

    def test_resource_policy_and_decode_limits_do_not_hide_other_transport_failures(self):
        labels = ("CORS_MISSING", "CORS_DUPLICATE", "CORS_MISMATCH",
                  "RESOURCE_DENIED", "ORIGIN_BLOCKED", "TICKET_MISSING", "HTTP_CLOSING",
                  "DECODED_SIZE", "BROTLI_WINDOW", "BROTLI_MEMORY", "INVALID_URL",
                  "INVALID_HOST", "APK_SIZE", "ISOLATED_HTTPS")
        events = "".join(f"web-online: error {i} {code}\r\n"
                         for i, code in enumerate(labels, 1))
        report = diagnostics(START + events + "web-online: error 22 RESOURCE_DENIED /secret\n")
        self.assertEqual(report["transport_errors"], dict.fromkeys(labels, 1) | {"NETWORK": 1})
        self.assertNotIn("secret", repr(report))

    def test_failed_requests_only_export_approved_categories(self):
        lines = ("web-online: error 1 TLS_CERTIFICATE\r\n"
                 "web-online: error 2 BODY_TRUNCATED\nweb-online: error 2 BODY_TRUNCATED\n"
                 "web-online: error 3 https://private.test/?token=123\n"
                 "web-online: error 4 PROXY_CONNECT_403 private\nweb-online: error 5 BODY_TRUNCATED\n"
                 "web-online: error 6 Прокси запретил соединение с сайтом\n"
                 "web-online: error 7 SCRIPT_SIZE\nweb-online: done 8 403 9 site.test text/html\n")
        sample = diagnostics(lines)
        self.assertEqual(sample["transport_errors"], dict(TLS_CERTIFICATE=1, BODY_TRUNCATED=2,
                                                        NETWORK=2, PROXY_CONNECT_403=1, SCRIPT_SIZE=1))
        self.assertEqual(sum(sample["transport_errors"].values()), sample["errors"])
        self.assertEqual(sample["responses"]["html"]["statuses"], {"403": 1})
        self.assertNotIn("private", repr(sample))
        self.assertNotIn("token", repr(sample))
        self.assertNotIn("transport_errors", diagnostics(RESPONSE))

    def test_exact_connect_code_is_required_when_the_guest_sanitizes_errors(self):
        for code, result in (("PROXY_CONNECT_403", "proxy_denied"), ("PROXY_CONNECT_407", "network_error"),
                             ("PROXY_CONNECT_403 private", "network_error"), ("HTTP_TIMEOUT", "network_error")):
            _, event = observe(START + "web-online: error 8 " + code, "site.test", set(), 1., 0., 2.)
            self.assertEqual(event["result"], result)
            self.assertEqual(event.get("connect_status"), 403 if result == "proxy_denied" else None)
            self.assertNotIn("private", repr(event))

    def test_finished_responses_preserve_fixed_types_and_status_counts_only(self):
        log = ("web-online: done 1 200 600000 private.test application/javascript\n"
               "web-online: done 2 200 524288 private.test text/javascript;charset=q\n"
               "web-online: done 3 403 12 private.test application/x-javascript\n"
               "web-online: done 4 200 400 private.test TEXT/CSS\n"
               "web-online: done 5 200 200 private.test private/type\n"
               "web-online: done 6 200 0 private.test \n"
               "web-online: done 7 999 500 private.test image/svg+xml\n"
               "web-online: error 8 private-error\n"
               "web-online: js-cost 2 1 48 300 414 0 3 1 0 77 123 45 18750 0 167 34 0\n")
        report = diagnostics(log)
        self.assertNotIn("private", repr(report))
        parts = report["responses"]
        self.assertEqual(parts["js"], dict(count=2, bytes=1124288, over_512k=1, over_2m=0, over_4m=0,
                                           largest=600000, statuses={"200": 2}))
        self.assertEqual(parts["legacy_js"]["statuses"], {"403": 1})
        self.assertEqual(parts["image"]["statuses"], {"invalid": 1})
        self.assertEqual(parts["css"]["bytes"], 400)
        self.assertEqual(parts["other"]["count"], 1)
        self.assertEqual(parts["empty"]["largest"], 0)
        self.assertEqual(report["script_cost"]["phases"]["classic"]["worker_ms"], 18.75)
        self.assertEqual(report["script_cost"]["phases"]["ready"]["calls"], 3)
        self.assertEqual(report["errors"], 1)

    def test_published_v8_errors_separate_admission_from_execution_and_missing_fetches(self):
        old = "web-online: js-errors 1 1 0 0 2 0 0\nweb-online: scripts 1 1 published 1\n"
        line = "web-online: js-errors 2 1 3 2 40 4 5\r\n"
        sample = diagnostics(old + START + RESPONSE + WORKER + line +
                             PUBLICATION.replace("published 0", "published 13"), 8)
        self.assertEqual(sample["script_breakdown"], dict(
            tag_limit=1, byte_limit=3, unavailable=2, submitted=40, dom_errors=4, v8_exceptions=5))
        self.assertEqual(settlement({"result": "html"}, sample), "published_with_errors")
        self.assertNotIn("script_breakdown", diagnostics(START + line + RESPONSE + PUBLICATION, 8))
        clean = diagnostics("web-online: js-errors 2 0 0 1 0 0 0\n" + PUBLICATION)
        self.assertEqual(clean["script_breakdown"]["unavailable"], 1)

    def test_breakdown_is_never_guessed_or_copied_from_another_document(self):
        line = "web-online: js-errors 2 1 3 2 40 4 5\n"
        end = PUBLICATION.replace("published 0", "published 13")
        for log in (line + PUBLICATION, end + line, line + line + end,
                    line + end.replace("published", "failed"),
                    line.replace(" 40 ", " 4 ") + end, line.replace(" 40 ", " 4294967296 ") + end,
                    line.replace("errors 2", "errors 3") + end, line.rstrip() + " private\n" + end):
            report = diagnostics(log)
            self.assertNotIn("script_breakdown", report)
            self.assertNotIn("private", repr(report))

    def test_v8_exception_kinds_belong_to_one_published_batch_only(self):
        counts = "web-online: js-errors 2 1 0 0 41 0 3\r\n"
        kinds = "web-online: js-kinds 2 0 0 1 2 0 0 0\r\n"
        end = PUBLICATION.replace("published 0", "published 4")
        report = diagnostics(counts + kinds + RESPONSE + WORKER + counts + kinds + end, 8)
        self.assertEqual(report["v8_exception_kinds"], dict(
            compile=0, module=0, reference=1, type=2, range=0, syntax=0, other=0))
        self.assertEqual(report["script_breakdown"]["v8_exceptions"], 3)
        self.assertEqual(settlement({"result": "html"}, report), "published_with_errors")
        old = diagnostics(counts + end)
        self.assertNotIn("v8_exception_kinds", old)
        self.assertEqual(old["script_breakdown"], report["script_breakdown"])
        zero = diagnostics("web-online: js-errors 2 0 0 0 1 0 0\n"
                           "web-online: js-kinds 2 0 0 0 0 0 0 0\n" + PUBLICATION)
        self.assertEqual(sum(zero["v8_exception_kinds"].values()), 0)

    def test_api_clues_use_local_names_and_only_actual_script_ordinals(self):
        prefix = ("web-online: js-errors 2 0 0 0 42 0 2\n"
                  "web-online: js-kinds 2 0 0 1 1 0 0 0\n"
                  "web-online: js-globals 2 0\n")
        end = PUBLICATION.replace("published 0", "published 2")
        a = 1 << 16 | 1 << 12 | 62
        b = 42 << 16 | 3 << 12 | 332
        row = f"web-online: js-api 2 {a} {b}\n"
        self.assertEqual(diagnostics(prefix + row + end)["v8_api_clues"], {
            "reference": dict(script=1, operation="undefined", api="Document"),
            "type": dict(script=42, operation="read_undefined", api="appendChild"),
        })
        for line in (row + row, row.replace("api 2 ", "api 3 "), row.strip() + " private\n",
                     f"web-online: js-api 2 {b} {a}\n", f"web-online: js-api 2 0 {b}\n",
                     f"web-online: js-api 2 {a} {b + 65536}\n",
                     f"web-online: js-api 2 {a} {2 << 16 | 7 << 12 | 684}\n"):
            sample = diagnostics(prefix + line + end)
            self.assertNotIn("v8_api_clues", sample)
            self.assertNotIn("private", repr(sample))

    def test_api_source_kinds_belong_to_the_two_clues_of_one_published_document(self):
        prefix = ("web-online: js-errors 2 0 0 0 121 0 2\n"
                  "web-online: js-kinds 2 0 0 1 1 0 0 0\n"
                  "web-online: js-globals 2 0\n")
        end = PUBLICATION.replace("published 0", "published 2")
        a = 14 << 16 | 1 << 12 | 213
        b = 120 << 16 | 3 << 12 | 511
        clues = f"web-online: js-api 2 {a} {b}\n"
        # Source kinds in these fixtures are synthetic.
        row = "web-online: js-source 2 2 1\r\n"
        other = "web-online: js-source 3 3 4\n"
        old = diagnostics(prefix + clues + end)["v8_api_clues"]
        report = diagnostics(prefix + clues + other + row + end)
        self.assertEqual(report["v8_api_clues"], {
            "reference": dict(script=14, operation="undefined", api="Path2D",
                              source_kind="external_classic"),
            "type": dict(script=120, operation="read_undefined", api="length",
                         source_kind="inline_classic"),
        })
        modules = diagnostics(prefix + clues + "web-online: js-source 2 3 4\n" + end)
        self.assertEqual(modules["v8_api_clues"]["reference"]["source_kind"], "inline_module")
        self.assertEqual(modules["v8_api_clues"]["type"]["source_kind"], "external_module")
        for data in (row + clues + end, clues + end + row, clues + other + end,
                     clues + row * 2 + end, clues + row.strip() + " private\n" + end,
                     *(clues + f"web-online: js-source 2 {bad}\n" + end
                       for bad in ("0 1", "2 0", "2 5", "2 -1", "02 1", "2", "2 1 0"))):
            sample = diagnostics(prefix + data)
            self.assertEqual(sample["v8_api_clues"], old)
            self.assertNotIn("private", repr(sample))
        self.assertNotIn("v8_api_clues", diagnostics(prefix + row + end))
        failed = diagnostics(prefix + clues + row + end.replace("published", "failed"))
        self.assertNotIn("v8_api_clues", failed)

    def test_receiver_is_optional_and_cannot_change_the_failed_property(self):
        prefix = ("web-online: js-errors 2 0 0 0 120 0 1\n"
                  "web-online: js-kinds 2 0 0 0 1 0 0 0\n"
                  "web-online: js-globals 2 0\n")
        end = PUBLICATION.replace("published 0", "published 1")
        source = "web-online: js-source 2 0 2\n"
        row = "web-online: js-receiver 2 37\n"

        def first(data):
            return diagnostics(prefix + data)["v8_api_clues"]["type"]

        for ordinal, ident, api in ((9, 0, None), (120, 511, "length")):
            clue = f"web-online: js-api 2 0 {ordinal << 16 | 3 << 12 | ident}\n"
            old = first(clue + source + end)
            self.assertEqual(old, dict(script=ordinal, operation="read_undefined", api=api,
                                       source_kind="external_classic"))
            for code, receiver in [(0, "unknown"), (1, "short_identifier"), (37, "plugins"),
                                   (63, "implementation"), (96, "prototype")]:
                self.assertEqual(first(clue + source + f"web-online: js-receiver 2 {code}\n" + end),
                                 dict(old, receiver=receiver))
            for invalid in (row + source + end, source + end + row, source + row * 2 + end,
                            source + row.replace(" 2 ", " 3 ") + end,
                            *(source + f"web-online: js-receiver 2 {value}\n" + end for value in
                              ("97", "000", "-1", "255", "1000", "1 2", "3 private"))):
                self.assertEqual(first(clue + invalid), old)
            self.assertNotIn("receiver", first(clue + row + end))
            self.assertNotIn("receiver", first(clue + source.replace("0 2", "0 4") + row + end))
        other = f"web-online: js-api 2 0 {1 << 16 | 4 << 12}\n"
        self.assertNotIn("receiver", first(other + source + row + end))

    def test_prototype_site_requires_empty_candidates_and_an_exact_wire_vocabulary(self):
        prefix = ("web-online: js-errors 2 0 0 0 9 0 1\n"
                  "web-online: js-kinds 2 0 0 0 1 0 0 0\n"
                  "web-online: js-globals 2 0\n"
                  f"web-online: js-api 2 0 {9 << 16 | 3 << 12 | 573}\n"
                  "web-online: js-source 2 0 2\n"
                  "web-online: js-receiver 2 1\n")
        end = PUBLICATION.replace("published 0", "published 1")
        empty = "web-online: js-candidates 2 0 0 0 0\n"
        row = "web-online: js-prototype-site 2 7 1 4 559\r\n"

        def first(data):
            return diagnostics(prefix + data)["v8_api_clues"]["type"]

        old = first(empty + end)
        site = dict(use="descriptor", binding="parameter", stop="expression", member="parentNode")
        self.assertEqual(first(empty + row + end), dict(old, prototype_site=site))
        unknown = row.replace("7 1 4 559", "2 6 9 0")
        self.assertEqual(first(empty + unknown + end)["prototype_site"],
                         dict(use="member", binding="global_index", stop="clipped_syntax", member=None))
        for code, why in enumerate(("observer_inactive", "no_missing_read", "name_budget", "trace_budget",
                                    "last_name_unlisted", "stack_unavailable", "context_mismatch",
                                    "initializer_mismatch", "candidate_filtered",
                                    "present_after_install", "present_at_exception", "proxy_in_chain",
                                    "prototype_depth_limit", "presence_check_failed"), 10):
            detail = row.replace("7 1 4 559", f"6 6 {code} 0")
            self.assertEqual(first(empty + detail + end)["prototype_site"],
                             dict(use="object_create", binding="global_index", stop="expression",
                                  member=None, computed_read=why))
        for bad in ("6 6 24 0", "6 6 19 1", "6 1 23 0", "6 6 10 1", "6 6 10 0 private", "6 1 10 0", "2 6 10 0",
                    "14 1 4 559", "7 9 4 559", "7 1 10 559", "7 1 4 684", "6 1 4 559",
                    "-1 1 4 559", "7 1 4 559 private", "7 1 4", "7 1 04 559"):
            self.assertEqual(first(empty + row.replace("7 1 4 559", bad) + end), old)
        for tail in (row + empty + end, empty + row + row + end, empty + end + row,
                     empty + row.replace("site 2", "site 3") + end):
            self.assertEqual(first(tail), old)
        for prior in ("", empty.replace("2 0", "2 320"), empty + empty):
            self.assertNotIn("prototype_site", first(prior + row + end))

    def test_missing_globals_need_the_exact_prototype_read_and_own_publication(self):
        prefix = ("web-online: js-errors 2 0 0 0 9 0 1\n"
                  "web-online: js-kinds 2 0 0 0 1 0 0 0\n"
                  "web-online: js-globals 2 0\n")
        end = PUBLICATION.replace("published 0", "published 1")
        word = 9 << 16 | 3 << 12 | 573
        clue = f"web-online: js-api 2 0 {word}\nweb-online: js-source 2 0 2\n"
        receiver = "web-online: js-receiver 2 1\n"
        row = "web-online: js-candidates 2 320 11 0 0\r\n"

        def first(data):
            return diagnostics(prefix + data)["v8_api_clues"]["type"]

        old = first(clue + receiver + end)
        self.assertEqual(old, dict(script=9, operation="read_undefined", api="prototype",
                                   source_kind="external_classic", receiver="short_identifier"))
        self.assertEqual(first(clue + receiver + row + end),
                         dict(old, nearby_missing_globals=["XPathResult", "AudioContext"]))
        empty = row.replace("320 11", "0 0")
        self.assertEqual(first(clue + receiver + empty + end), dict(old, nearby_missing_globals=[]))
        full = row.replace("320 11 0 0", "1 11 91 320")
        self.assertEqual(first(clue + receiver.replace("2 1", "2 2") + full + end),
                         dict(old, receiver="identifier", nearby_missing_globals=[
                             "AbortController", "AudioContext", "HTMLButtonElement", "XPathResult"]))
        for data in (row + receiver + end, receiver + end + row, receiver + row * 2 + end,
                     receiver + row.replace(" 2 ", " 3 ") + end,
                     *(receiver + f"web-online: js-candidates 2 {bad}\n" + end for bad in (
                         "321 0 0 0", "1 11 1 0", "11 0 1 0", "0 0 0 1", "320 0",
                         "320 0 0 0 0", "1 2 3 -1", "1 0 00 0", "1 0 0 private"))):
            self.assertEqual(first(clue + data), old)
        for data in (clue, clue + receiver.replace("2 1", "2 0"),
                     clue + receiver.replace("2 1", "2 3"),
                     clue.replace("0 2\n", "0 3\n") + receiver,
                     clue.replace(str(word), str(word - 1)) + receiver,
                     clue.replace(str(word), str(word + 4096)) + receiver):
            self.assertNotIn("nearby_missing_globals", first(data + row + end))
        failed = prefix + clue + receiver + row + end.replace("published", "failed")
        self.assertNotIn("v8_api_clues", diagnostics(failed))

    def test_changed_api_vocabulary_does_not_rename_a_missing_interface(self):
        from pathlib import Path
        from unittest.mock import patch
        from web_origins import api_clues
        log = ("web-online: js-globals 2 0\nweb-online: js-api 2 0 78397\n"
               "web-online: js-source 2 0 2\nweb-online: js-receiver 2 1\n"
               "web-online: js-candidates 2 320 0 0 0\n" + PUBLICATION)
        names = (Path(__file__).parent / "fixtures/elf/v8-api-names.inc").read_text("ascii")
        modified = names.replace('"XPathResult"', '"XPrivate"')
        with patch.object(Path, "read_text", return_value=modified):
            self.assertIsNone(api_clues(log, 2, {"type": 1, "reference": 0}, 1))

    def test_zero_source_slots_require_absent_clues_and_old_reports_keep_their_shape(self):
        prefix = ("web-online: js-errors 2 0 0 0 1 0 1\n"
                  "web-online: js-kinds 2 0 0 0 1 0 0 0\n"
                  "web-online: js-globals 2 0\n")
        end = PUBLICATION.replace("published 0", "published 1")
        api = f"web-online: js-api 2 0 {1 << 16}\n"
        source = "web-online: js-source 2 0 2\n"
        old = {"type": dict(script=1, operation="unknown", api=None)}
        self.assertEqual(diagnostics(prefix + api + end)["v8_api_clues"], old)
        mismatch = diagnostics(prefix + api + "web-online: js-source 2 1 2\n" + end)
        self.assertEqual(mismatch["v8_api_clues"], old)
        current = diagnostics(prefix + api + source + end)
        self.assertEqual(current["v8_api_clues"],
                         {"type": dict(old["type"], source_kind="external_classic")})
        clean = ("web-online: js-errors 2 0 0 0 1 0 0\n"
                 "web-online: js-kinds 2 0 0 0 0 0 0 0\n"
                 "web-online: js-globals 2 0\n")
        empty = "web-online: js-api 2 0 0\nweb-online: js-source 2 0 0\n"
        self.assertEqual(diagnostics(clean + empty + PUBLICATION)["v8_api_clues"], {})
        self.assertNotIn("v8_api_clues", diagnostics(clean + PUBLICATION))

    def test_missing_bodies_and_standard_names_require_matching_published_counts(self):
        counts = "web-online: js-errors 2 0 0 17 42 0 2\r\n"
        missing = "web-online: js-missing 2 14 0 0 1 1 1 0\r\n"
        kinds = "web-online: js-kinds 2 0 0 2 0 0 0 0\r\n"
        names = f"web-online: js-globals 2 {(1 << 63) | 1}\r\n"
        end = PUBLICATION.replace("published 0", "published 2")
        report = diagnostics(counts + missing + kinds + names + end)
        self.assertEqual(report["missing_scripts"], dict(
            request_limit=14, policy=0, integrity=0, transport=1, http=1, body=1, other=0))
        self.assertEqual(report["v8_reference_globals"], ["window", "WebGLRenderingContext"])
        self.assertEqual(diagnostics(counts + kinds + "web-online: js-globals 2 0\n"
                                     + end)["v8_reference_globals"], [])
        for bad in (missing + counts, counts + missing * 2, counts + missing.replace("14", "13"),
                    counts + missing.replace("missing 2", "missing 1"),
                    counts + missing.rstrip() + " private\n"):
            partial = diagnostics(bad + kinds + end)
            self.assertNotIn("missing_scripts", partial)
            self.assertNotIn("private", repr(partial))
        for bad in (names + kinds, names, kinds + names * 2, kinds + names.replace("globals 2", "globals 1"),
                    kinds + names.rstrip() + " private\n", kinds + "web-online: js-globals 2 7\n",
                    kinds + f"web-online: js-globals 2 {1 << 64}\n", kinds + end + names):
            partial = diagnostics(counts + bad + end)
            self.assertNotIn("v8_reference_globals", partial)
            self.assertNotIn("private", repr(partial))

    def test_malformed_or_unconfirmed_exception_kinds_never_enter_the_report(self):
        counts = "web-online: js-errors 2 0 0 0 41 0 3\n"
        kinds = "web-online: js-kinds 2 1 1 0 0 0 1 0\n"
        end = PUBLICATION.replace("published 0", "published 3")
        for log in (kinds + end, kinds + counts + end, counts + end + kinds,
                    counts + kinds + kinds + end, counts + kinds + PUBLICATION,
                    counts + kinds + end.replace("published", "failed"),
                    counts + kinds.replace("kinds 2", "kinds 3") + end,
                    counts + kinds.replace(" 1 1 ", " 1 2 ") + end,
                    counts + kinds.replace(" 1 1 ", " 1 4294967296 ") + end,
                    counts + kinds.rstrip() + " private\n" + end,
                    counts + kinds[:-3] + "\n" + end):
            report = diagnostics(log)
            self.assertNotIn("v8_exception_kinds", report)
            self.assertNotIn("private", repr(report))

    def test_v8_empty_or_stale_phase_array_is_not_a_zero_cost_measurement(self):
        zero = "web-online: js-cost 2" + " 0" * 16 + "\n"
        other = "web-online: js-cost 3" + " 1" * 16 + "\n"
        self.assertNotIn("script_cost", diagnostics(WORKER + PUBLICATION + other + zero))
        self.assertNotIn("script_cost", diagnostics(WORKER + PUBLICATION + other))

    def test_large_bodies_distinguish_current_and_legacy_script_limits(self):
        sizes = [524288, 2097152, 2097153, 4194304, 4194305]
        log = "".join(f"web-online: done {i} 200 {size} private.test text/javascript\n"
                      for i, size in enumerate(sizes, 1))
        js = diagnostics(log)["responses"]["js"]
        self.assertEqual((js["over_512k"], js["over_2m"], js["over_4m"]), (4, 3, 1))

    def test_resource_attribution_is_aggregated_for_the_last_document_only(self):
        page = "web-online: page 100 2 timeout 232 21 1 48 0 46 0 0\n"
        metrics = ("web-online: assets 2 3 4 25 5 4 0 2 1 0 3 0 1 1 2000000 730000 5500000\r\n"
                   "web-online: assets 1 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n"
                   "web-online: assets 2 9 1 1 extra\n")
        report = diagnostics(metrics + page)
        self.assertEqual(report["assets"]["single_js_limit"], 4)
        self.assertEqual(report["assets"]["total_js_limit"], 25)
        self.assertEqual(report["assets"]["loaded_js"], 3)
        self.assertEqual(report["assets"]["asset_bytes"], 5500000)
        self.assertNotIn("assets", diagnostics(metrics))
        self.assertNotIn("assets", diagnostics(metrics + page.replace("100 2", "100 12")))

    def test_transfer_overlap_and_frame_progress_use_guest_time(self):
        log = ("web-online: timing 4 start 10000 0\nweb-online: timing 4 first_body 11500 0\n"
               "web-online: timing 4 transfer 14000 512\nweb-online: done 4 200 512 secret.test text/css\n"
               "web-online: timing 5 start 10500 0\nweb-online: timing 5 first_body 13000 0\n"
               "web-online: timing 5 transfer 15000 554\n"
               "web-online: done 5 200 554 secret.test application/x-javascript;charset=utf-8\n"
               "web-online: done 6 200 125 secret.test application/vnd.apple.mpegurl\n"
               "web-online: scripts 22000 3 published 2\n"
               "web-online: page 24000 3 idle 10 8 1 5 0 1 0 2\n"
               "web-online: video 29000 6 1 0 0\n")
        sample = diagnostics(log, 4)
        self.assertEqual(sample["overlap"]["css_js_ms"], 3.5)
        self.assertEqual(sample["body_overlap"]["css_js_ms"], 1)
        self.assertEqual(sample["responses"]["hls"]["count"], 1)
        self.assertEqual(sample["script_sample"]["since_request_ms"], 12)
        self.assertEqual(sample["page_sample"]["since_request_ms"], 14)
        self.assertEqual(sample["videos"][0]["first_submission_ms"], 19)
        self.assertNotIn("sample_fps", sample["videos"][0])
        self.assertNotIn("secret.test", str(sample))
        sample = diagnostics(log + "web-online: video 49000 6 2 20000 0\n"
                                   "web-online: video 69000 6 3 40000 0\n", 4)
        self.assertEqual(sample["videos"][0]["sample_fps"], 50)

    def test_watch_page_keycodes_preserve_case_and_query(self):
        codes = list(address_keys(HOSTS[0], WATCH[0]))
        self.assertIn(("shift", "slash"), codes)
        self.assertIn(("equal",), codes)
        self.assertEqual(codes[-11:], [
            ("j",), ("shift", "n"), ("shift", "q"), ("shift", "x"),
            ("shift", "a"), ("shift", "c"), ("9",), ("shift", "i"),
            ("shift", "v"), ("shift", "r"), ("w",)])
        self.assertEqual(list(address_keys(HOSTS[1], WATCH[1]))[-4:],
                         [("n",), ("a",), ("s",), ("a",)])

    def test_denied_connect_is_distinct_from_http_and_observed_on_host(self):
        _, event = observe(START + "web-online: error 8 Прокси запретил соединение с сайтом",
                           "site.test", set(), 12.2, 12., 12.295)
        self.assertEqual(event, dict(origin="site.test", ticket=8, submit_ms=295.,
                                     observed_ms=95., result="proxy_denied", connect_status=403))
        _, event = observe(START + "web-online: done 8 403 71 site.test text/html",
                           "site.test", set(), None, 1., 2.)
        self.assertEqual(event["result"], "http_response")
        self.assertNotIn("connect_status", event)
        self.assertIsNone(event["observed_ms"])

    def test_first_new_navigation_owns_the_report_even_after_a_redirect(self):
        log = ("web-online: start 7 site.test\nweb-online: error 7 previous\n"
               "web-online: start 9 other.test\n" + START +
               "web-online: timing 8 start 3000 0\nweb-online: timing 8 transfer 7000 500\n"
               "web-online: done 8 200 500 redirected.test text/html\n")
        _, event = observe(log, "site.test", {7}, 8.4, 8., 8.6)
        self.assertEqual(event["result"], "html")
        self.assertEqual(event["ticket"], 8)
        self.assertEqual(event["guest_transfer_ms"], 4.)

    def test_unknown_and_empty_responses_never_pass_as_html(self):
        self.assertEqual(observe(START, "site.test", {8}, None, 5., 6.), (None, None))
        self.assertEqual(observe(START, "site.test", set(), None, 5., 6.), (6., None))
        for end in ("error 8 private-token", "done 8 200 0 site.test text/html",
                    "done 8 200 10 site.test application/javascript"):
            _, event = observe(START + "web-online: " + end, "site.test", set(), 5., 4., 6.)
            self.assertNotEqual(event["result"], "html")
            self.assertNotIn("private-token", repr(event))


if __name__ == "__main__":
    main()
