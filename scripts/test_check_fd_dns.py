"""Regression for the FD resolver evidence, using only built-in fixture names."""
from pathlib import Path
import runpy
import unittest

HERE = Path(__file__).parent
validate = runpy.run_path(str(HERE / "check-fd-dns.py"))["validate"]
ptr6 = runpy.run_path(str(HERE / "orbita-test-dns.py"))["PTR6"]


def wire(*rows):
    return "".join("FD_FIXTURE_DNS_ANSWER\nFD_FIXTURE_DNS_DETAIL " + row + "\n" for row in rows)


Core = [
    "orbita.test 1 0 1", "orbita.test 28 0 1", "orbita.lab.test 1 0 1",
    "orbita.lab.test 28 0 1", "2.2.0.10.in-addr.arpa 12 0 1", ptr6 + " 12 0 1",
]
Extra = [
    "absolute 1 0 1", "order.test 1 0 1", "cache.test 1 0 1",
    "dnssec-edns.test 1 0 2", "negcache.test 1 3 0", "negdata.test 1 0 0",
    "ndots.test.lab.test 1 0 1",
]


class FdDnsVerifier(unittest.TestCase):
    def test_accepts_both_processes_and_other_expected_queries(self):
        self.assertEqual(validate(wire(*(Core + Core + Extra + ["<other> 1 3 0"]))), 20)

    def test_neither_two_lines_nor_high_volume_can_substitute_for_evidence(self):
        for fake in [wire(*Core[:2]), wire(*(["<other> 1 3 0"] * 69))]:
            with self.subTest(size=len(fake)), self.assertRaises(ValueError):
                validate(fake)

    def test_rejects_missing_ipv6_duplicate_ipv4_and_wrong_negative_kind(self):
        for rows in [
            Core + Core[:1] + Core[2:] + Extra,
            Core + Core + Extra + Core[:1],
            Core + Core + [r.replace("negdata.test 1 0 0", "negdata.test 1 3 0") for r in Extra],
        ]:
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                validate(wire(*rows))

    def test_rejects_truncated_capture_log(self):
        with self.assertRaisesRegex(ValueError, "incomplete"):
            validate(wire(*(Core + Core + Extra)) + "FD_FIXTURE_DNS_ANSWER\n")
