"""Independent, offline tests for the terminal's required guest receipts."""
from pathlib import Path
import runpy
import unittest

console = runpy.run_path(str(Path(__file__).with_name("qemu-v8-console.py")))
check = console["check"]
cases = console["CASES"]


def record(pid, expr, out, status):
    return (f"native: V8 terminal input_bytes=11 expression={str(expr).lower()} sdk=0 network=offline\n"
            "native: ORBIMG console bytes=52626501 regions=4\n"
            f"native: Linux ring3 pid={pid} calls=500 exit={status} load_ms=9 run_ms=88 peak_threads=1 unknown=0\n"
            f"native: ORBIMG streams stdout={len(out)} stderr={24 if status else 0}\n")


BOOT = ("UEFI entry reached\n"
        "desktop: v8 runtime pinned (direct ORBIMG)\n"
        "desktop: v8 terminal protocol enabled\n")
LOG = BOOT + "".join(record(i + 8, expr, data, status)
                     for i, (_, _, data, status, expr) in enumerate(cases))
OUTPUTS = [row[2] for row in cases]


class Console(unittest.TestCase):
    def test_isolated_processes_and_exception_then_success(self):
        rows = check(LOG, OUTPUTS)
        self.assertEqual(len(rows), len(cases))
        self.assertEqual([r["status"] for r in rows], [0, 0, 0, 1, 0, 0])
        self.assertEqual(check(LOG.replace("\n", "\r\n"), OUTPUTS), rows)

    def test_correct_text_cannot_mask_replay_fallback_or_wrong_syscalls(self):
        for log in [
            BOOT + LOG, LOG.replace("pid=9", "pid=8"), LOG.replace("unknown=0", "unknown=1", 1),
            LOG.replace("expression=true", "expression=false", 1),
            LOG.replace("exit=1", "exit=0"), LOG.replace("console bytes=", "legacy bytes="),
            LOG.replace("streams stdout=", "ignored stdout="), LOG + "desktop: load browser pid=50",
            LOG + "desktop: v8 worker started", LOG.replace("protocol enabled", "missing"),
            LOG.replace("peak_threads=1", "peak_threads=2", 1),
        ]:
            with self.assertRaises(ValueError):
                check(log, OUTPUTS)

    def test_byte_comparison_is_required_alongside_all_launch_records(self):
        for outputs in [OUTPUTS[:-1], [b"45\n", *OUTPUTS[1:]], OUTPUTS + [b""]]:
            with self.assertRaises(ValueError):
                check(LOG, outputs)


if __name__ == "__main__":
    unittest.main()
