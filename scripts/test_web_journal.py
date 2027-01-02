"""Check the guest export validator against mixed order and private data."""
from pathlib import Path
import unittest
from web_journal import require_worker, verify_errors, verify_fetch_order, verify_warnings


class Requests(unittest.TestCase):
    base = "http://10.0.2.2:19228"
    error = f"GET Fetch {base}/tide HTTP 404 330 B ERROR Content-Type=text/html Content-Length=330 15 ms\n"
    json = f"GET Fetch {base}/report HTTP 200 11 B Content-Type=application/json Content-Length=11\n"
    ok = f"GET Fetch {base}/ready HTTP 200 2 B Content-Type=text/plain 4 ms\n"
    rows = error + json + ok

    def test_v8_page_requires_the_worker_and_transfer_before_ready(self):
        article = (Path(__file__).parent / "fixtures/web/journal.html").read_bytes()
        required = require_worker(article)
        self.assertIn(b"const workerRequired = true;", required)
        self.assertIn(b"station.postMessage(wind, {transfer: [wind.buffer]})", required)
        self.assertIn(b"postMessage(wind, [wind.buffer])", required)
        self.assertNotIn(b"const workerRequired = false;", required)
        for bad in (required, article + article, article.replace(b"stationWorker(report)", b"report")):
            with self.assertRaises(ValueError):
                require_worker(bad)

    def test_single_error_and_all_fetch_sorted(self):
        verify_errors(self.error, self.base)
        verify_fetch_order(self.rows, self.base)

    def test_incomplete_or_leaking_error(self):
        for bad in (self.rows, self.error[:-1], self.error.replace("404", "200"),
                    self.error.replace("tide", "tide?ticket=private"),
                    self.error.replace("tide", "tide#fragment"),
                    self.error.replace(" 15 ms", " Set-Cookie=secret")):
            with self.assertRaises(RuntimeError):
                verify_errors(bad, self.base)

    def test_bad_rows_never_pass(self):
        for bad in (self.json + self.error + self.ok, self.error + self.ok + self.ok,
                    self.rows.replace("330", "7"), self.rows.replace("11 B", "12 B"),
                    self.rows.replace("report", "report?station=7"),
                    self.rows.replace(" Fetch ", " Doc "), self.rows + "\n",
                    self.rows.replace("10.0.2.2", "10x0x2x2")):
            with self.assertRaises(RuntimeError):
                verify_fetch_order(bad, self.base)

    # A caught refusal must not suppress the request warning or produce a
    # network row. The URL, key and value never belong in the exported log.
    def test_local_refusal_and_server_warning_are_both_exported_once(self):
        page = "207 ms [warn] Tide forecast 404\n"
        local = ("207 ms [warn] Fetch/XHR blocked before send - "
                 "unrecognized header, restricted field\n")
        verify_warnings(page + local)
        verify_warnings(local + page)
        for bad in (page, local, page + page, local + local, local + page + local,
                    page + local.rstrip(), "document" + page + local,
                    page + local.replace("unrecognized", "X-Private"),
                    page + local.replace("field", "field secret-value")):
            with self.assertRaises(RuntimeError):
                verify_warnings(bad)


if __name__ == "__main__":
    unittest.main()
