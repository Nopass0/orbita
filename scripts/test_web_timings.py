"""Unit checks for the real network trace analyser. No browser fixtures."""
from unittest import TestCase, main

from web_timings import summary


class SpeedTests(TestCase):
    def test_worker_cost_separates_user_script_load_and_dom_publication(self):
        profiles = summary("web-online: js-cost 7 1 2 3 4 5 6 7 8 1000 2000 3000 4000 "
                           "5000 6000 7000 8000\r\nweb-online: js-cost 8 1 2\n")["script_costs"]
        self.assertEqual(len(profiles), 1)
        self.assertEqual(profiles[0]["worker_ms"], 36)
        self.assertEqual(profiles[0]["document"], 7)
        self.assertEqual(profiles[0]["phases"]["ready"], dict(worker_ms=6, calls=6))
        self.assertEqual(profiles[0]["phases"]["flush"], dict(worker_ms=7, calls=7))

    def test_parallel_requests_do_not_imply_concurrent_body_delivery(self):
        report = summary("""web-online: timing 1 start 1000 0
web-online: timing 1 first_body 2000 0
web-online: timing 1 transfer 4000 10
web-online: done 1 200 10 domain.test text/css
web-online: timing 2 start 2500 0
web-online: timing 2 first_body 4000 0
web-online: timing 2 transfer 7000 10
web-online: done 2 200 10 domain.test application/javascript
web-online: timing 3 start 3000 0
web-online: timing 3 first_body 3200 0
web-online: timing 3 transfer 6000 10
web-online: done 3 200 10 domain.test image/png
web-online: timing 4 start 1000 0
web-online: timing 4 transfer 9000 10
web-online: done 4 503 10 domain.test text/css
web-online: timing 5 start 1 0
web-online: done 5 200 10 domain.test text/css""")
        self.assertEqual(report["in_flight"], dict(
            samples=3, peak=3, busy_ms=6, parallel_ms=3.5, css_js_ms=1.5))
        self.assertEqual(report["receiving_body"], dict(
            samples=3, peak=2, busy_ms=5, parallel_ms=2.8, css_js_ms=0))

    def test_script_status_is_separate_from_script_delivery(self):
        data = summary("""web-online: timing 1 start 1500 0
web-online: scripts 3800 2 published 0
web-online: scripts 4050 3 failed 1""")
        self.assertEqual([v["status"] for v in data["scripts"]], ["published", "failed"])
        self.assertEqual(data["scripts"][0]["since_request_ms"], 2.3)
        self.assertEqual(data["scripts"][1]["errors"], 1)

    def test_dynamic_page_phases_are_distinct_from_initial_script_success(self):
        data = summary("""web-online: timing 1 start 1500 0
web-online: scripts 3800 2 published 0
web-online: page 3900 2 network 50 0 3 20 24 0 32 0
web-online: page 5200 2 idle 1100 790 11 46 24 2 42 0
web-online: page 8800 2 engine 1100 790 11 48 24 3 43 1
web-online: page 9000 2 malformed 1 2 3 4 5 6 7 8""")
        self.assertEqual([p["state"] for p in data["pages"]], ["network", "idle", "engine"])
        self.assertEqual(data["pages"][1]["boxes"], 790)
        self.assertEqual(data["pages"][2]["since_request_ms"], 7.3)
        self.assertEqual(data["pages"][2]["errors"], 1)
        self.assertEqual(len(data["scripts"]), 1)

    def test_video_excludes_initial_pause_and_reports_the_last_sample_only(self):
        data = summary("""web-online: timing 7 start 300 0
web-online: video 3300 5 1 0 0
web-online: video 10100000 5 2 33333 0
web-online: video 10300000 6 1 0 0
web-online: video 11100000 5 30 1033333 2
web-online: video 11300000 6 2 120000 0""")
        a, b = data["videos"]
        self.assertEqual(a["sample_fps"], 28)
        self.assertEqual(a["first_submission_ms"], 3)
        self.assertEqual(a["skipped"], 2)
        self.assertEqual(a["media_elapsed_ms"], 1000)
        self.assertNotIn("sample_fps", b)

    def test_seeks_and_replacements_cannot_inflate_a_frame_rate(self):
        data = summary("""web-online: video 100 10 1 0 0
web-online: video 200 10 2 100 0
web-online: video 300 10 3 200 0
web-online: video 400 10 4 0 0""")
        self.assertEqual(data["videos"], [dict(samples=1, submitted=4, pts_us=0, skipped=0)])

    def test_interleaved_downloads_use_transfer_bytes_before_decompression(self):
        report = summary("""0.5s web-online: timing 7 start 300 0
web-online: start 7 cdn.example.org
web-online: timing 8 start 500 0
web-online: timing 7 first_body 20300 12000
web-online: timing 8 first_body 30500 1100
web-online: timing 7 transfer 100300 125000
web-online: timing 7 transfer 100301 750000
web-online: timing 7 decoded 104300 1500000
web-online: done 7 200 1500000 cdn.example.org application/javascript
web-online: timing 8 transfer 30500 1100
web-online: done 8 200 1100 example.org text/css""")
        self.assertEqual(report["success"], 2)
        self.assertEqual(report["received_bytes"], 126100)
        self.assertEqual(report["delivered_bytes"], 1501100)
        item = report["requests"][7]
        self.assertEqual(item["effective_mbit_s"], 10)
        self.assertEqual(item["first_body_ms"], 20)
        self.assertEqual(item["body_span_ms"], 80)
        self.assertEqual(item["end_to_end_ms"], 100)
        self.assertEqual(item["decode_ms"], 4)
        self.assertEqual(item["ready_ms"], 104)
        self.assertNotIn("effective_mbit_s", report["requests"][8])
        self.assertNotIn("body_span_ms", report["requests"][8])

    def test_redirect_includes_time_but_never_combines_bodies(self):
        report = summary("""web-online: timing 5 start 1000 0
web-online: start 5 example.org
web-online: timing 5 first_body 1500 4
web-online: timing 5 transfer 2700 230
web-online: timing 5 redirect 2900 0
web-online: timing 5 first_body 6000 16384
web-online: timing 5 transfer 101000 100000
web-online: done 5 206 100000 media.example.org video/mp4""")
        item = report["requests"][5]
        self.assertEqual(item["redirects"], 1)
        self.assertEqual(item["origin"], "media.example.org")
        self.assertEqual(item["first_body_ms"], 5)
        self.assertEqual(item["effective_mbit_s"], 8)
        self.assertEqual(report["received_bytes"], 100000)

    def test_failures_cache_and_zero_elapsed_do_not_produce_a_rate(self):
        report = summary("""web-online: timing 1 start 10 0
web-online: timing 1 transfer 12 3145728
web-online: error 1 connection closed
web-online: timing 2 start 20 0
web-online: timing 2 decoded 25 200000
web-online: done 2 200 200000 pypi.org text/html
web-online: timing 3 start 30 0
web-online: timing 3 transfer 30 400000
web-online: done 3 200 400000 pypi.org image/svg+xml
web-online: timing 4 start 31 0
web-online: timing 4 transfer 35 400000
web-online: done 4 403 400000 example.org text/plain
web-online: timing 5 start 41 0
web-online: done 6 304 0 example.org text/css
web-online: timing 7 start 42 0
web-online: timing 7 transfer 38 500000
web-online: done 7 200 500000 example.org text/css""")
        self.assertEqual((report["observed"], report["success"], report["failed"],
                          report["unclassified"]), (7, 3, 2, 2))
        for row in report["requests"].values():
            self.assertNotIn("effective_mbit_s", row)
        self.assertNotIn("transfer_bytes", report["requests"][2])


if __name__ == "__main__":
    main()
