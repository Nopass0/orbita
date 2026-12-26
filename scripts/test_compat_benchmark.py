"""Exercise the UEFI CLI measurement protocol without any executable inputs."""
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import patch

HERE = Path(__file__).parent
with patch.object(sys, "path", [str(HERE), *sys.path]):
    bench = runpy.run_path(str(HERE / "bench-compat-uefi.py"))

Samples = bench["Samples"]


class BenchmarkFixture(unittest.TestCase):
    def test_one_median_per_command_and_per_invocation(self):
        samples = Samples()
        stamp = 6
        samples.record("UEFI preparing", stamp)
        for name, steps in bench["STEPS"].items():
            samples.record(f"COMPAT_BATCH {name} {steps} 6", stamp)
            for tick in range(1, 10):
                stamp += 600 * tick
                samples.record(f"COMPAT_TICK {name} {tick} {60 * tick}\r\n", stamp)
            entry = samples.series[name]
            self.assertEqual(entry["median_cpu_ns"], 500)
            self.assertEqual(entry["median_tcg_ticks"], 50)
        self.assertFalse(samples.ready)
        samples.record("COMPAT_BENCH_PASS", stamp)
        self.assertTrue(samples.ready)
        with self.assertRaises(ValueError):
            samples.record("COMPAT_BENCH_PASS", stamp)

    def test_missing_changed_and_out_of_order_workloads_are_refused(self):
        for line in (
            "COMPAT_BENCH_PASS",
            "COMPAT_BATCH gunzip 55230 6",
            "COMPAT_BATCH gunzip 55231 5",
            "COMPAT_BATCH xxd 2478 6",
            "COMPAT_TICK gunzip 1 6",
            "COMPAT_OTHER gunzip 1 6",
        ):
            with self.subTest(line=line), self.assertRaises(ValueError):
                Samples().record(line, 1)

    def test_serial_output_cannot_synthesize_missing_time_samples(self):
        samples = Samples()
        samples.record("COMPAT_BATCH gunzip 55231 6", 100)
        samples.record("COMPAT_TICK gunzip 1 60", 200)
        for line, stamp in (
            ("COMPAT_BATCH gunzip 55231 6", 300),
            ("COMPAT_TICK gunzip 1 60", 300),
            ("COMPAT_TICK gunzip 3 60", 300),
            ("COMPAT_TICK gunzip 2 60", 200),
            ("COMPAT_TICK gunzip 2 60", 100),
            ("COMPAT_TICK gunzip 2 0", 300),
            ("COMPAT_TICK xxd 2 60", 300),
        ):
            with self.subTest(line=line, stamp=stamp), self.assertRaises(ValueError):
                samples.record(line, stamp)
        self.assertEqual(samples.series["gunzip"]["cpu_ns"], [16])


if __name__ == "__main__":
    unittest.main()
