"""Navigation reports must keep proxy and site status codes distinct."""
from unittest import TestCase, main

from web_origins import HOSTS, WATCH, address_keys, diagnostics, observe, plan


START = "web-online: start 8 site.test\n"


class OriginTests(TestCase):
    def test_cold_and_same_tab_runs_use_identical_targets(self):
        for watch in [True, False]:
            yt, tw = plan("both", watch)
            self.assertEqual(plan("youtube", watch), [yt])
            self.assertEqual(plan("twitch", watch), [tw])
            self.assertEqual(tw[0], HOSTS[1])
            self.assertEqual(tw[1:], ("/nasa", "channel") if watch else ("/", "home"))
        with self.assertRaises(ValueError):
            plan("untrusted", True)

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
        self.assertEqual(parts["js"], dict(count=2, bytes=1124288, over_512k=1,
                                           largest=600000, statuses={"200": 2}))
        self.assertEqual(parts["legacy_js"]["statuses"], {"403": 1})
        self.assertEqual(parts["image"]["statuses"], {"invalid": 1})
        self.assertEqual(parts["css"]["bytes"], 400)
        self.assertEqual(parts["other"]["count"], 1)
        self.assertEqual(parts["empty"]["largest"], 0)
        self.assertEqual(report["script_cost"]["phases"]["classic"]["worker_ms"], 18.75)
        self.assertEqual(report["script_cost"]["phases"]["ready"]["calls"], 3)
        self.assertEqual(report["errors"], 1)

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
