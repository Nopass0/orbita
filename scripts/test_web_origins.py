"""Navigation reports must keep proxy and site status codes distinct."""
from unittest import TestCase, main

from web_origins import (HOSTS, WATCH, address_keys, diagnostics, observe, plan,
                         scripts_published, settlement, wait_for_sample)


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
                            ["--origins", "--scripts", "--settle-seconds", "150"], ["--scripts"]):
                with patch("sys.argv", [path, "--out", "unused", *options]):
                    online()
                self.assertEqual(run.call_args.kwargs["memory_mib"], 3072)
                self.assertEqual(run.call_args.kwargs["cpus"], 2)
            run.reset_mock()
            for options in (["--scripts"], ["--settle-seconds", "151"], ["--actions"]):
                with patch("sys.argv", [path, "--out", "unused", "--origins", *options]), \
                        patch("sys.stderr"), self.assertRaises(SystemExit):
                    online()
            run.assert_not_called()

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
                               scripts=True, seconds=1, settle_seconds=1)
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
                    patch("builtins.print") as output, self.assertRaisesRegex(RuntimeError, "V8"):
                probe(qmp, root, root, None, args, Mock(return_value=(Mock(), None)))
            reports = json.loads((root / "origins.json").read_text())
            self.assertEqual([r["guest"] for r in reports],
                             [{"cpus": 2, "memory_mib": 3072, "accelerator": "kvm"}] * 2)
            self.assertEqual([r["status"] for r in reports], [200, 200])
            self.assertEqual([r["settle"]["status"] for r in reports],
                             ["published_with_errors", "published"])
            self.assertEqual([r["sample"]["v8"]["document"] for r in reports], [2, 3])
            output.assert_called_with("BROWSER_ONLINE_ORIGINS_HTML_PASS", flush=True)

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

    def test_guest_sample_contains_only_bounded_diagnostic_fields(self):
        report = diagnostics(START + "web-online: error 8 private-value\n"
                             "web-online: page 100 5 busy 11 8 2 4 3 1 1 0\n"
                             "gui stats updates_per_s=9\n")
        self.assertEqual(report["cycles"], 1)
        self.assertEqual(report["page_sample"]["nodes"], 11)
        self.assertEqual(report["errors"], 1)
        for item in ["private-value", "site.test"]:
            self.assertNotIn(item, repr(report))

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
