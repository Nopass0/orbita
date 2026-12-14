import runpy
from pathlib import Path
import unittest

checker = runpy.run_path(str(Path(__file__).with_name("check-fd-dns-fixture.py")))


def lines_for(profile):
    prefix = checker["PREFIX"]
    return [prefix + question + "\n"
            for question, count in checker["EXPECTED"][profile].items()
            for _ in range(count)]


class FdDnsFixture(unittest.TestCase):
    def test_exact_types_hosts_and_ports_pass(self):
        for profile in ("standard", "default"):
            checker["check"](profile, ["ignored startup log\n", *reversed(lines_for(profile))])

    def test_missing_extra_same_total_wrong_type_and_port_fail(self):
        standard = lines_for("standard")
        wrong_port = standard[0].replace("5399 ", "53 ", 1)
        for rows in [standard[:-1], [*standard, standard[0]],
                     [*standard[:-1], standard[0]], [wrong_port, *standard[1:]],
                     [*standard, "FD_FIXTURE_DNS_ANSWER\n"]]:
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                checker["check"]("standard", rows)

    def test_wrong_profile_is_not_accepted(self):
        with self.assertRaises(ValueError):
            checker["check"]("default", lines_for("standard"))
