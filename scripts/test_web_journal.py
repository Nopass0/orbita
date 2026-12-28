"""Check the guest export validator against mixed order and private data."""
import unittest
from web_journal import verify_errors, verify_fetch_order


class Requests(unittest.TestCase):
    base = "http://10.0.2.2:19228"
    error = f"GET Fetch {base}/tide HTTP 404 330 B ERROR Content-Type=text/html Content-Length=330 15 ms\n"
    json = f"GET Fetch {base}/report HTTP 200 11 B Content-Type=application/json Content-Length=11\n"
    ok = f"GET Fetch {base}/ready HTTP 200 2 B Content-Type=text/plain 4 ms\n"
    rows = error + json + ok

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


if __name__ == "__main__":
    unittest.main()
