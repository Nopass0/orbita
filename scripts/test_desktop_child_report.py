import unittest

import desktop_child_report as report

JOB = {"pid": 3, "mount_ms": 70}
ROW = "usb-child-exit: pid=3 seq=1 exec=1 kept=0 code=0 signal=11 threads=2\r\n"
TOTAL = "usb-child-summary: pid=3 children=1 threads=3 overflow=0\n"


class ChildReport(unittest.TestCase):
    def test_absent_data_is_distinct_from_zero_and_delayed_totals(self):
        self.assertIsNone(report.read("", "other\n", JOB))
        zero = TOTAL.replace("children=1 threads=3", "children=0 threads=0")
        self.assertEqual(report.read("", zero, JOB)["exits"], [])
        text = zero + ROW + TOTAL + ROW.replace("seq=1", "seq=2").replace(
            "code=0 signal=11 threads=2", "code=139 signal=0 threads=4")
        result = report.read("start\n", "start\n" + text + "progress", JOB)
        self.assertEqual(len(result["summaries"]), 2)
        self.assertEqual([(r["code"], r["signal"]) for r in result["exits"]], [(0, 11), (139, 0)])

    def test_invalid_format_owner_and_counter_sequences(self):
        for value in [ROW + ROW, ROW.strip(), "x" + ROW, ROW + TOTAL + TOTAL, TOTAL,
                      ROW.replace("code=0", "code=139"), ROW.replace("signal=11", "signal=65"),
                      ROW.replace("exec=1", "exec=2"), ROW.replace("seq=1", "seq=01"),
                      ROW.replace("seq=1", "seq=2"), ROW.replace("pid=3", "pid=9"),
                      ROW.replace("kept=0", "kept=2"), ROW.replace("pid=3", "pid=3 text=x"),
                      ROW.replace("threads=2", "threads=4294967296"),
                      ROW + TOTAL.replace("overflow=0", "overflow=1"),
                      ROW + TOTAL.replace("threads=3", "threads=1")]:
            with self.assertRaises(ValueError):
                report.read("", value, JOB)
        for before, after, owner in ((ROW, ROW, JOB), ("abc", ROW, JOB), ("", ROW, {"pid": 3})):
            with self.assertRaises(ValueError):
                report.read(before, after, owner)

    def test_first_32_and_explicit_overflow(self):
        full = "".join(ROW.replace("seq=1", f"seq={i}") for i in range(1, 33))
        overflow = TOTAL.replace("children=1", "children=33").replace("overflow=0", "overflow=1")
        data = report.read("", full + overflow, JOB)
        self.assertEqual(len(data["exits"]), 32)
        self.assertEqual(data["summaries"][0]["children"], 33)
        for invalid in (full + ROW.replace("seq=1", "seq=33"), full + overflow.replace("overflow=1", "overflow=0"),
                        full + "".join(overflow.replace("threads=3", f"threads={i+3}") for i in range(17))):
            with self.assertRaises(ValueError):
                report.read("", invalid, JOB)
